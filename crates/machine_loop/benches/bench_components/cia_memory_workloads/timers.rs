use super::super::measurement::{measure, Options, Report, Workload};
use cia::Cia;
use serde_json::{json, Value};

pub(super) const STOPPED: &str = "CIA-01-stopped";
pub(super) const CASCADE: &str = "CIA-01-cascade";

const CCKS: u32 = 16_386;
const INITIAL_PHASE: u32 = 2;
const CCKS_PER_E_CLOCK: u32 = 5;
const RELOAD_A: u16 = 17;
const RELOAD_B: u16 = 5;

fn prepare(cascade: bool) -> Result<Cia, String> {
    let mut cia = Cia::new();
    let start = u8::from(cascade);
    if !cia.set_talo(RELOAD_A as u8)
        || !cia.set_tahi(0)
        || !cia.set_tblo(RELOAD_B as u8)
        || !cia.set_tbhi(0)
        || !cia.set_cra(0x10 | start)
        || !cia.set_crb(0x50 | start)
        || !cia.set_icr(0x82)
    {
        return Err("CIA timer setup writes were refused".to_owned());
    }
    for _ in 0..INITIAL_PHASE {
        cia.step_cck();
    }
    if timer_a(&cia) != RELOAD_A
        || timer_b(&cia) != RELOAD_B
        || u32::from(cia.eclock_phase) != INITIAL_PHASE
        || cia.icr_debug() != 0
        || cia.cra() != start
        || cia.crb() != 0x40 | start
    {
        return Err("CIA timer registers did not capture the fixture settings".to_owned());
    }
    Ok(cia)
}

fn timer_a(cia: &Cia) -> u16 {
    u16::from_be_bytes([cia.tahi(), cia.talo()])
}

fn timer_b(cia: &Cia) -> u16 {
    u16::from_be_bytes([cia.tbhi(), cia.tblo()])
}

#[derive(Default)]
struct Work {
    ccks: u32,
    rising_edges: u32,
    falling_edges: u32,
    underflows_a: u32,
    underflows_b: u32,
}

impl Work {
    fn observation(&self, phase: u32, counter_a: u16, counter_b: u16, icr: u8) -> Value {
        json!({
            "units": self.ccks,
            "ccks": self.ccks,
            "rising_e_edges": self.rising_edges,
            "falling_e_edges": self.falling_edges,
            "timer_a_underflows": self.underflows_a,
            "timer_b_underflows": self.underflows_b,
            "final_e_phase": phase,
            "final_timer_a": counter_a,
            "final_timer_b": counter_b,
            "final_icr": icr,
        })
    }
}

struct ExpectedState {
    phase: u32,
    rising_edges: u32,
    counter_a: u16,
    counter_b: u16,
    underflows_a: u32,
    underflows_b: u32,
    icr: u8,
}

fn expected_state(ccks: u32, cascade: bool) -> ExpectedState {
    let elapsed = INITIAL_PHASE + ccks;
    let rising_edges = elapsed / CCKS_PER_E_CLOCK;
    let counts_a = rising_edges * u32::from(cascade);
    let (a_period, b_period) = (u32::from(RELOAD_A) + 1, u32::from(RELOAD_B) + 1);
    let underflows_a = counts_a / a_period;
    let underflows_b = underflows_a / b_period;
    // Both timer requests latch. Only Timer B is unmasked in this fixture.
    let icr = if underflows_b != 0 {
        0x83
    } else {
        u8::from(underflows_a != 0)
    };
    ExpectedState {
        phase: elapsed % CCKS_PER_E_CLOCK,
        rising_edges,
        counter_a: RELOAD_A - (counts_a % a_period) as u16,
        counter_b: RELOAD_B - (underflows_a % b_period) as u16,
        underflows_a,
        underflows_b,
        icr,
    }
}

fn step(
    cia: &mut Cia,
    mut observe: impl FnMut(&Cia, u32) -> Result<(), String>,
) -> Result<Work, String> {
    let mut work = Work::default();
    let (mut previous_a, mut previous_b) = (timer_a(cia), timer_b(cia));
    for cck in 1..=CCKS {
        cia.step_cck();
        work.ccks = cck;
        match cia.eclock_phase {
            0 => {
                work.rising_edges += 1;
                let (a, b) = (timer_a(cia), timer_b(cia));
                work.underflows_a += u32::from(a > previous_a);
                work.underflows_b += u32::from(b > previous_b);
                (previous_a, previous_b) = (a, b);
            }
            2 => work.falling_edges += 1,
            _ => {}
        }
        observe(cia, cck)?;
    }
    Ok(work)
}

fn verify_schedule(cascade: bool) -> Result<(), String> {
    let mut cia = prepare(cascade)?;
    step(&mut cia, |cia, cck| {
        let expected = expected_state(cck, cascade);
        if u32::from(cia.eclock_phase) != expected.phase
            || timer_a(cia) != expected.counter_a
            || timer_b(cia) != expected.counter_b
            || cia.icr_debug() != expected.icr
            || cia.irq_pending() != (expected.icr & 0x80 != 0)
        {
            return Err(format!(
                "CIA E-clock, counter or interrupt mismatch at CCK {cck}"
            ));
        }
        Ok(())
    })?;
    if cia.icr() != expected_state(CCKS, cascade).icr || cia.icr_debug() != 0 || cia.irq_pending() {
        return Err("CIA interrupt register read did not return and clear the requests".to_owned());
    }
    Ok(())
}

pub(super) fn run(options: &Options, cascade: bool) -> Result<Report, String> {
    verify_schedule(cascade)?;
    let ending = expected_state(CCKS, cascade);
    let expected = Work {
        ccks: CCKS,
        rising_edges: ending.rising_edges,
        falling_edges: CCKS / CCKS_PER_E_CLOCK,
        underflows_a: ending.underflows_a,
        underflows_b: ending.underflows_b,
    }
    .observation(ending.phase, ending.counter_a, ending.counter_b, ending.icr);
    measure(
        options,
        Workload {
            id: if cascade { CASCADE } else { STOPPED },
            fixture: "one CIA with released inputs, loaded timers and Timer B interrupt enabled",
            unit: "CCK",
            expected: expected.clone(),
        },
        || prepare(cascade),
        |cia| step(cia, |_, _| Ok(())),
        |cia, work| {
            let actual = work.observation(
                u32::from(cia.eclock_phase),
                timer_a(cia),
                timer_b(cia),
                cia.icr_debug(),
            );
            if actual != expected {
                return Err(format!("CIA timer work was {actual}, expected {expected}"));
            }
            Ok(actual)
        },
    )
}
