use paula::audio::{Audio, AudioState, StereoSample};
use serde_json::json;

use super::super::measurement::{measure, Options, Report, Workload};

#[allow(dead_code)]
#[path = "../../../../paula/src/audio_tables.rs"]
mod audio_tables;

const PAL_CCK_HZ: usize = 3_546_895;
const PCM_RATE: usize = 44_100;
const DMA_CCKS: usize = 16_000;
const PCM_CCKS: usize = 6_400;
const VOLUMES: [u8; 4] = [41, 23, 58, 31];

#[derive(Clone, Copy)]
struct Step {
    cck: usize,
    side: usize,
    delta: i32,
}

fn sample_count(ccks: usize) -> usize {
    ccks * PCM_RATE / PAL_CCK_HZ
}

// Sum full step responses as in Paula's audio output tests. The table
// coefficients are shared with the renderer, and the step times and levels
// come from the fixture's channel schedule.
fn reference_pcm(steps: &[Step], ccks: usize, filter: bool) -> Vec<StereoSample> {
    let table = if filter {
        &audio_tables::BLEP_A500_PAL_FILTER_ON
    } else {
        &audio_tables::BLEP_A500_PAL_FILTER_OFF
    };
    let rate = PCM_RATE as i64;
    let scale = 131_072 * rate;
    (1..=sample_count(ccks))
        .map(|ordinal| {
            let time = (ordinal * PAL_CCK_HZ) as i64;
            let mut sides = [0; 2];
            for step in steps {
                let age = time - step.cck as i64 * rate;
                if age < 0 {
                    continue;
                }
                let index = (age / rate) as usize;
                let correction = table.get(index).map_or(0, |&value| {
                    let fraction = age % rate;
                    i64::from(value) * (rate - fraction)
                        + i64::from(table.get(index + 1).copied().unwrap_or(0)) * fraction
                });
                sides[step.side] += i64::from(step.delta) * (scale - correction);
            }
            let [left, right] = sides.map(|side| (side * 2 / scale).clamp(-32768, 32767) as i16);
            StereoSample { left, right }
        })
        .collect()
}

fn channel_steps(channel: usize, transitions: &[(usize, i8)]) -> impl Iterator<Item = Step> + '_ {
    let mut previous = 0;
    transitions.iter().map(move |&(cck, sample)| {
        let level = i32::from(sample) * i32::from(VOLUMES[channel]);
        let delta = level - previous;
        previous = level;
        Step {
            cck,
            side: usize::from(channel == 0 || channel == 3),
            delta,
        }
    })
}

fn check_pcm(actual: &[StereoSample], expected: &[StereoSample]) -> Result<(), String> {
    if actual.len() != expected.len() {
        return Err(format!(
            "PCM ring returned {} pairs, expected {}",
            actual.len(),
            expected.len()
        ));
    }
    if let Some((index, (got, want))) = actual
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (got, want))| got != want)
    {
        return Err(format!("PCM pair {index} was {got:?}, expected {want:?}"));
    }
    Ok(())
}

fn check_clock(mut audio: Audio, ccks: usize) -> Result<(), String> {
    let next_pair = ((sample_count(ccks) + 1) * PAL_CCK_HZ).div_ceil(PCM_RATE);
    for cck in ccks + 1..=next_pair {
        audio.step_cck(0x0f);
        if audio.samples_available() != usize::from(cck == next_pair) {
            return Err(format!(
                "PCM clock phase after {ccks} CCKs differed from the schedule"
            ));
        }
    }
    Ok(())
}

const DMA_PERIODS: [usize; 4] = [124, 173, 229, 311];
const DMA_LENGTHS: [u16; 4] = [3, 4, 5, 6];
const DMA_SERVICE_DELAY: usize = 8;

#[derive(Debug, PartialEq, Eq)]
struct DmaReceipt {
    requested: bool,
    data: u16,
    remaining: u16,
    restart: bool,
}

struct DmaGrant {
    cck: usize,
    channel: usize,
    receipt: DmaReceipt,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ChannelTrace {
    samples: Vec<(usize, i8)>,
    requests: Vec<(usize, bool)>,
    restarts: Vec<(usize, u16)>,
    interrupts: Vec<usize>,
}

fn dma_word(channel: usize, index: usize) -> u16 {
    let high = 128 + (channel * 19 + index * 13) % 127;
    let low = 1 + (channel * 23 + index * 7) % 126;
    u16::from_be_bytes([high as u8, low as u8])
}

fn dma_schedule(active: bool) -> (Vec<DmaGrant>, [ChannelTrace; 4]) {
    let mut grants = Vec::new();
    let traces = std::array::from_fn(|channel| {
        let mut trace = ChannelTrace::default();
        if !active {
            return trace;
        }
        let first = 2 + channel;
        let second = first + DMA_SERVICE_DELAY;
        let period = DMA_PERIODS[channel];
        let length = DMA_LENGTHS[channel];
        let mut grant = |cck, data, remaining, restart| {
            grants.push(DmaGrant {
                cck,
                channel,
                receipt: DmaReceipt {
                    requested: true,
                    data,
                    remaining,
                    restart,
                },
            });
        };
        // The first grant is discarded. The second begins playback and
        // requests the following word immediately.
        grant(first, 0x7eaa, length - 1, true);
        grant(second, dma_word(channel, 1), length - 1, false);
        trace.requests.push((0, true));
        trace.restarts.push((first, length - 1));
        trace.interrupts.push(first);

        for (index, cck) in (second..=DMA_CCKS).step_by(2 * period).enumerate() {
            let [high, low] = dma_word(channel, index + 1).to_be_bytes();
            trace.samples.push((cck, high as i8));
            if cck + period <= DMA_CCKS {
                trace.samples.push((cck + period, low as i8));
            }
            if index != 0 {
                trace.requests.push((cck, true));
                if (index + 1) % usize::from(length) == 0 {
                    trace.interrupts.push(cck);
                }
            }
            let service = cck + DMA_SERVICE_DELAY;
            if service < DMA_CCKS {
                let used = (index + 2) as u16 % length;
                grant(
                    service,
                    dma_word(channel, index + 2),
                    length - used,
                    used == 0,
                );
                trace.requests.push((service, false));
                if used == 0 {
                    trace.restarts.push((service, length));
                }
            }
        }
        trace
    });
    grants.sort_unstable_by_key(|grant| (grant.cck, grant.channel));
    (grants, traces)
}

fn prepare_dma(active: bool) -> Audio {
    let mut audio = Audio::default();
    if active {
        for (channel, period) in DMA_PERIODS.into_iter().enumerate() {
            audio.set_per(channel, period as u16);
            audio.set_vol(channel, VOLUMES[channel]);
            audio.set_len(channel, DMA_LENGTHS[channel]);
            audio.set_channel_dma(channel, true);
        }
    }
    audio
}

fn clock_dma(
    audio: &mut Audio,
    grants: &[DmaGrant],
    receipts: &mut Vec<DmaReceipt>,
    mut inspect: impl FnMut(&mut Audio, usize),
) {
    let mut grants = grants.iter().peekable();
    inspect(audio, 0);
    for cck in 0..DMA_CCKS {
        while let Some(grant) = grants.next_if(|grant| grant.cck == cck) {
            let requested = audio.channels[grant.channel].dma_request;
            audio.set_dat(grant.channel, grant.receipt.data, false);
            let channel = audio.channels[grant.channel];
            receipts.push(DmaReceipt {
                requested,
                data: channel.dat,
                remaining: channel.words_remaining,
                restart: channel.restart_request,
            });
            inspect(audio, cck);
        }
        audio.step_cck(0);
        inspect(audio, cck + 1);
    }
}

#[derive(Clone, Copy, Default)]
struct ChannelObservation {
    sample: i8,
    request: bool,
    restart: bool,
}

fn replay_dma(
    active: bool,
    grants: &[DmaGrant],
    expected: &[ChannelTrace; 4],
) -> Result<(), String> {
    let mut audio = prepare_dma(active);
    let mut receipts = Vec::with_capacity(grants.len());
    let mut traces: [ChannelTrace; 4] = std::array::from_fn(|_| ChannelTrace::default());
    let mut previous = [ChannelObservation::default(); 4];
    clock_dma(&mut audio, grants, &mut receipts, |audio, cck| {
        for (index, trace) in traces.iter_mut().enumerate() {
            let channel = audio.channels[index];
            let last = &mut previous[index];
            if channel.current_sample != last.sample {
                trace.samples.push((cck, channel.current_sample));
            }
            if channel.dma_request != last.request {
                trace.requests.push((cck, channel.dma_request));
            }
            if channel.restart_request && !last.restart {
                trace.restarts.push((cck, channel.words_remaining));
            }
            if audio.poll_channel_irq(index) {
                trace.interrupts.push(cck);
            }
            *last = ChannelObservation {
                sample: channel.current_sample,
                request: channel.dma_request,
                restart: channel.restart_request,
            };
        }
    });
    for (channel, (actual, expected)) in traces.iter().zip(expected).enumerate() {
        if actual != expected {
            return Err(format!(
                "audio channel {channel} request, byte, reload or IRQ trace differed from the schedule"
            ));
        }
    }
    Ok(())
}

pub(super) fn dma(options: &Options, active: bool) -> Result<Report, String> {
    let (id, fixture) = if active {
        ("PAU-01-active", "paula-audio-dma-pal-v1")
    } else {
        ("PAU-01-quiet", "paula-audio-idle-pal-v1")
    };
    let (grants, traces) = dma_schedule(active);
    replay_dma(active, &grants, &traces)?;
    let steps = traces
        .iter()
        .enumerate()
        .flat_map(|(channel, trace)| channel_steps(channel, &trace.samples))
        .collect::<Vec<_>>();
    let expected_pcm = reference_pcm(&steps, DMA_CCKS, false);
    let expected = json!({
        "units": DMA_CCKS,
        "dma_words": grants.len(),
        "byte_transitions": steps.len(),
        "requests": traces.iter().flat_map(|trace| &trace.requests).filter(|(_, pending)| *pending).count(),
        "reloads": traces.iter().map(|trace| trace.restarts.len().saturating_sub(1)).sum::<usize>(),
        "interrupts": traces.iter().map(|trace| trace.interrupts.len()).sum::<usize>(),
        "pcm_pairs": expected_pcm.len(),
    });
    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "cck",
            expected: expected.clone(),
        },
        || Ok((prepare_dma(active), Vec::with_capacity(grants.len()))),
        |(audio, receipts)| {
            clock_dma(audio, &grants, receipts, |_, _| {});
            Ok(())
        },
        |(audio, receipts), _| {
            if receipts.len() != grants.len() {
                return Err("audio DMA grant count differed from the schedule".into());
            }
            for (receipt, grant) in receipts.iter().zip(&grants) {
                if *receipt != grant.receipt {
                    return Err(format!(
                        "audio DMA channel {} grant at CCK {} returned {receipt:?}, expected {:?}",
                        grant.channel, grant.cck, grant.receipt
                    ));
                }
            }
            let mut audio = audio.clone();
            let mut pcm = vec![StereoSample::default(); audio.samples_available()];
            let count = audio.read_samples(&mut pcm);
            check_pcm(&pcm[..count], &expected_pcm)?;
            check_clock(audio, DMA_CCKS)?;
            Ok(expected.clone())
        },
    )
}

const PCM_PERIODS: [usize; 4] = [97, 181, 307, 419];
const PCM_WORDS: [[u16; 4]; 2] = [
    [0x4080, 0xb761, 0x1af0, 0xf74b],
    [0xd16f, 0x52af, 0x7fc4, 0x9362],
];
const SECOND_WORD_CCK: usize = 2048;
const DRAIN_INTERVAL: usize = 1600;
const DRAIN_COUNT: usize = PCM_CCKS / DRAIN_INTERVAL;
const FIRST_DRAIN_SIZE: usize = 11;

pub(super) fn pcm(options: &Options, filter: bool) -> Result<Report, String> {
    let (id, fixture) = if filter {
        ("PAU-02-filter-on", "paula-pcm-pal-filter-on-v1")
    } else {
        ("PAU-02-filter-off", "paula-pcm-pal-filter-off-v1")
    };
    let steps = PCM_PERIODS
        .into_iter()
        .enumerate()
        .flat_map(|(channel, period)| {
            let [hi_first, lo_first] = PCM_WORDS[0][channel].to_be_bytes();
            let [hi_next, lo_next] = PCM_WORDS[1][channel].to_be_bytes();
            channel_steps(
                channel,
                &[
                    (0, hi_first as i8),
                    (period, lo_first as i8),
                    (SECOND_WORD_CCK, hi_next as i8),
                    (SECOND_WORD_CCK + period, lo_next as i8),
                ],
            )
            .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let reference = reference_pcm(&steps, PCM_CCKS, filter);
    let expected = json!({
        "units": reference.len(),
        "ccks": PCM_CCKS,
        "manual_words": PCM_WORDS.len() * PCM_PERIODS.len(),
        "drains": 2 * DRAIN_COUNT,
    });
    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "stereo_pair",
            expected: expected.clone(),
        },
        || {
            let mut audio = Audio::default();
            audio.set_filter_enabled(filter);
            for (channel, period) in PCM_PERIODS.into_iter().enumerate() {
                audio.set_per(channel, period as u16);
                audio.set_vol(channel, VOLUMES[channel]);
            }
            Ok((
                audio,
                Vec::with_capacity(DRAIN_COUNT * (FIRST_DRAIN_SIZE + 32)),
            ))
        },
        |(audio, output)| {
            let mut drains = [[0; 2]; DRAIN_COUNT];
            let mut scratch = [StereoSample::default(); 32];
            for (segment, counts) in drains.iter_mut().enumerate() {
                let start = segment * DRAIN_INTERVAL;
                for cck in start..start + DRAIN_INTERVAL {
                    if cck == 0 || cck == SECOND_WORD_CCK {
                        for (channel, word) in
                            PCM_WORDS[usize::from(cck != 0)].into_iter().enumerate()
                        {
                            audio.set_dat(channel, word, false);
                        }
                    }
                    audio.step_cck(0x0f);
                }
                for (count, size) in counts.iter_mut().zip([FIRST_DRAIN_SIZE, scratch.len()]) {
                    *count = audio.read_samples(&mut scratch[..size]);
                    output.extend_from_slice(&scratch[..*count]);
                }
            }
            Ok(drains)
        },
        |(audio, output), drains| {
            for (segment, counts) in drains.iter().enumerate() {
                let pairs = sample_count((segment + 1) * DRAIN_INTERVAL)
                    - sample_count(segment * DRAIN_INTERVAL);
                if *counts != [FIRST_DRAIN_SIZE, pairs - FIRST_DRAIN_SIZE] {
                    return Err(format!(
                        "incorrect partial PCM drain sizes in segment {segment}: {counts:?}"
                    ));
                }
            }
            if audio.samples_available() != 0
                || audio
                    .channels
                    .iter()
                    .any(|channel| channel.state != AudioState::Idle)
            {
                return Err("PCM batch did not drain all samples or finish manual playback".into());
            }
            check_pcm(output, &reference)?;
            check_clock(audio.clone(), PCM_CCKS)?;
            Ok(expected.clone())
        },
    )
}
