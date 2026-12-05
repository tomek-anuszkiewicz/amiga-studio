use denise::frame_builder::{
    FrameBuilder, FRAME_BUFFER_CAPACITY, MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH, OPAQUE_BLACK,
};

use super::bench_denise_work::{verify_row, Work};

const FIELD_LINES: usize = MAX_FRAME_HEIGHT / 2;
const PAINTED_LINES: usize = FIELD_LINES - 2;
const SAMPLES_PER_LINE: usize = 704;
const DIRTY_SAMPLE: u32 = 0xffde_ad00;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Progressive,
    InterlacedExchange,
}

impl Case {
    pub(super) const ALL: [Self; 2] = [Self::Progressive, Self::InterlacedExchange];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Progressive => "FRM-01-progressive",
            Self::InterlacedExchange => "FRM-01-interlaced-exchange",
        }
    }

    pub(super) fn fixture_id(self) -> &'static str {
        "pal-patterned-field-v1"
    }

    pub(super) fn spare_pixels(self) -> Option<Vec<u32>> {
        (self == Self::InterlacedExchange).then(|| vec![DIRTY_SAMPLE; FRAME_BUFFER_CAPACITY])
    }

    pub(super) fn expected_work(self) -> Work {
        let rows_per_line = if self == Self::Progressive { 2 } else { 1 };
        let output_samples = PAINTED_LINES * SAMPLES_PER_LINE;
        Work {
            units: 1,
            lines: PAINTED_LINES,
            output_samples,
            stored_samples: output_samples * rows_per_line,
            cleared_samples: (FIELD_LINES * MAX_FRAME_WIDTH - output_samples) * rows_per_line,
            fields: 1,
            buffer_exchanges: usize::from(self == Self::InterlacedExchange),
            ..Work::default()
        }
    }

    pub(super) fn prepare(self) -> Trial {
        let mut frame = FrameBuilder::new();
        let interlaced = self == Self::InterlacedExchange;
        frame.set_field_mode(interlaced, false);
        let drawing = frame.frame_buffer_mut();
        let drawing_address = drawing.as_ptr();
        drawing.fill(DIRTY_SAMPLE);
        if interlaced {
            for (line, rows) in drawing.chunks_exact_mut(MAX_FRAME_WIDTH * 2).enumerate() {
                for (x, pixel) in rows[..MAX_FRAME_WIDTH].iter_mut().enumerate() {
                    *pixel = earlier_pixel(line, x);
                }
            }
            frame.finish_field(FIELD_LINES);
            frame.set_field_mode(true, true);
        }
        frame.begin_field();
        let input = (0..PAINTED_LINES)
            .flat_map(|line| {
                (0..SAMPLES_PER_LINE)
                    .step_by(4)
                    .map(move |x| std::array::from_fn(|offset| supplied_pixel(line, x + offset)))
            })
            .collect();
        Trial {
            case: self,
            initial_field: frame.frame_number,
            drawing_address,
            frame,
            input,
        }
    }
}

pub struct Trial {
    case: Case,
    initial_field: u64,
    drawing_address: *const u32,
    frame: FrameBuilder,
    input: Vec<[u32; 4]>,
}

impl Trial {
    pub(super) fn run(
        &mut self,
        exchange: impl FnOnce(&mut FrameBuilder) -> bool,
    ) -> Result<(), String> {
        let parity = usize::from(self.case == Case::InterlacedExchange);
        for (line, input) in self.input.chunks_exact(SAMPLES_PER_LINE / 4).enumerate() {
            let row = line * 2 + parity;
            for (cck, samples) in input.iter().enumerate() {
                self.frame.write_cck(cck * 4, row, *samples);
            }
            self.frame.clear_row_tail(row, SAMPLES_PER_LINE);
        }
        self.frame.finish_field(PAINTED_LINES);
        if self.case == Case::InterlacedExchange && !exchange(&mut self.frame) {
            return Err("the writer could not exchange its completed field".into());
        }
        Ok(())
    }

    pub(super) fn verify(&self, published: Option<&[u32]>) -> Result<Work, String> {
        let interlaced = self.case == Case::InterlacedExchange;
        if published.is_some() != interlaced {
            return Err("unexpected publication state for the completed field".into());
        }
        let fields = self
            .frame
            .frame_number
            .checked_sub(self.initial_field)
            .ok_or("field counter decreased")? as usize;
        let completed = self
            .frame
            .completed_field
            .ok_or("missing completed field")?;
        if fields != 1
            || !self.frame.frame_ready
            || !completed.uniform
            || completed.interlaced != interlaced
            || completed.odd != interlaced
            || completed.layout != self.frame.layout
        {
            return Err(format!(
                "unexpected completed field {completed:?} after {fields} fields"
            ));
        }
        if self.frame.row_stride() != MAX_FRAME_WIDTH
            || self.frame.height as usize != MAX_FRAME_HEIGHT
        {
            return Err("unexpected completed image geometry".into());
        }

        let image = self.frame.frame_buffer();
        let (samples, exchanges) = if let Some(published) = published {
            if published.as_ptr() != self.drawing_address || image.as_ptr() != published.as_ptr() {
                return Err("the completed allocation was not handed to the reader".into());
            }
            (published, 1)
        } else {
            (image.as_ref(), 0)
        };
        let mut work = self.verify_image(samples)?;
        work.fields = fields;
        work.units = fields;
        work.buffer_exchanges = exchanges;
        Ok(work)
    }

    fn verify_image(&self, image: &[u32]) -> Result<Work, String> {
        if image.len() != FRAME_BUFFER_CAPACITY {
            return Err(format!(
                "unexpected completed buffer length {}",
                image.len()
            ));
        }
        let interlaced = self.case == Case::InterlacedExchange;
        let mut work = Work::default();
        for (row, actual) in image.chunks_exact(MAX_FRAME_WIDTH).enumerate() {
            let line = row / 2;
            if interlaced && row % 2 == 0 {
                let expected: [u32; MAX_FRAME_WIDTH] =
                    std::array::from_fn(|x| earlier_pixel(line, x));
                verify_row(row, actual, &expected)?;
                continue;
            }
            let mut expected = [OPAQUE_BLACK; MAX_FRAME_WIDTH];
            if line < PAINTED_LINES {
                for (x, pixel) in expected[..SAMPLES_PER_LINE].iter_mut().enumerate() {
                    *pixel = supplied_pixel(line, x);
                }
                if row % 2 == 1 {
                    work.lines += 1;
                    work.output_samples += SAMPLES_PER_LINE;
                }
                work.stored_samples += SAMPLES_PER_LINE;
                work.cleared_samples += actual.len() - SAMPLES_PER_LINE;
            } else {
                work.cleared_samples += actual.len();
            }
            verify_row(row, actual, &expected)?;
        }
        Ok(work)
    }
}

// Unique values encode the source line and sample without using the renderer.
fn supplied_pixel(line: usize, x: usize) -> u32 {
    0xff80_0000 | ((line as u32) << 12) | x as u32
}

fn earlier_pixel(line: usize, x: usize) -> u32 {
    0xff40_0000 | ((line as u32) << 12) | (MAX_FRAME_WIDTH - x) as u32
}
