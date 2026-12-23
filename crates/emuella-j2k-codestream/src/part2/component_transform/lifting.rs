//! The array transforms that adjust one component at a time: both dependency
//! transforms (J.3.1.2) and the reversible decorrelation transform
//! (J.3.1.1.3).

use alloc::vec::Vec;

use super::selection::{Bits, Masks};
use super::{
    MAX_REVERSIBLE_MAGNITUDE, MCT, Part2Elements, integers, largest_magnitude, malformed,
    reversible_overflow,
};
use crate::Result;

const LIFTING_COUNT: &str = "a reversible decorrelation array must hold one row more than its collection has components, and as many columns";
const REVERSIBLE_DEPENDENCY_COUNT: &str = "a reversible dependency array must hold, for each component of its collection after the first, one element for each earlier component and a divisor";
pub(super) const DEPENDENCY_COUNT: &str = "an irreversible dependency array must hold, for each component of its collection, one element for each earlier component";

/// The elements of an irreversible dependency array over `components`
/// (Equation J-12): those of a triangle without its diagonal.
pub(super) fn dependency_elements(components: usize) -> Option<usize> {
    Some(components.checked_mul(components.checked_sub(1)?)? / 2)
}

/// The elements of row `component` of an irreversible dependency array, one
/// for each earlier component.
pub(super) fn dependency_row(elements: &[f64], component: usize) -> &[f64] {
    &elements[component * component.saturating_sub(1) / 2..][..component]
}

/// How the elements of a reversible array follow each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    /// `components + 1` rows of `components` elements (Equation J-6).
    Decorrelation,
    /// For each component after the first, one element for each earlier
    /// component and its divisor (Equation J-15).
    Dependency,
}

/// The checked array of a reversible transform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Lifting {
    layout: Layout,
    pub(super) components: usize,
    elements: Vec<i64>,
    /// For each step, the sum of its magnitudes without the divisor.
    magnitudes: Vec<u64>,
    /// For each step, the other components that it reads.
    masks: Masks,
}

/// One step: a component changes by the rounded quotient of a sum over
/// others.
struct Step<'a> {
    target: usize,
    /// The elements of the first components, the divisor at `target`.
    elements: &'a [i64],
}

impl Lifting {
    /// The count of elements that `layout` needs over `components`, and the
    /// message for any other.
    fn count(layout: Layout, components: usize) -> (Option<usize>, &'static str) {
        match layout {
            Layout::Decorrelation => (components.checked_mul(components + 1), LIFTING_COUNT),
            Layout::Dependency => (
                components
                    .checked_mul(components + 1)
                    .and_then(|elements| (elements / 2).checked_sub(1)),
                REVERSIBLE_DEPENDENCY_COUNT,
            ),
        }
    }

    /// The bytes that [`Self::masks`] takes over `components`.
    pub(super) fn mask_bytes(components: usize) -> usize {
        Masks::bytes(components + 1, components)
    }

    /// Check the elements against the number of components: each step divides
    /// by a positive power of two, and the last one of a decorrelation also by
    /// the negative of one.
    pub(super) fn new(
        at: usize,
        elements: &Part2Elements,
        layout: Layout,
        components: usize,
    ) -> Result<Self> {
        let (count, message) = Self::count(layout, components);
        if Some(elements.len()) != count {
            return Err(malformed(at, MCT, message));
        }
        let mut lifting = Self {
            layout,
            components,
            elements: integers(at, elements)?,
            magnitudes: Vec::new(),
            masks: Masks::new(components),
        };
        let mut magnitudes = Vec::with_capacity(lifting.steps());
        let mut masks = Masks::new(components);
        for index in 0..lifting.steps() {
            let step = lifting.step(index);
            let divisor = step.elements[step.target];
            let size = if index == components {
                divisor.unsigned_abs()
            } else {
                u64::try_from(divisor).unwrap_or(0)
            };
            if !size.is_power_of_two() {
                return Err(malformed(
                    at,
                    MCT,
                    match layout {
                        Layout::Decorrelation => {
                            "a reversible decorrelation step must divide by a power of two"
                        }
                        Layout::Dependency => {
                            "a reversible dependency step must divide by a positive power of two"
                        }
                    },
                ));
            }
            magnitudes.push(
                step.elements
                    .iter()
                    .map(|element| element.unsigned_abs())
                    .sum::<u64>()
                    - size,
            );
            masks.push(
                step.elements
                    .iter()
                    .enumerate()
                    .map(|(component, element)| component != step.target && *element != 0),
            );
        }
        lifting.magnitudes = magnitudes;
        lifting.masks = masks;
        Ok(lifting)
    }

    /// Whether the array is one of `layout` over `components`, or the message
    /// that refuses it.
    pub(super) fn fits(
        &self,
        layout: Layout,
        components: usize,
    ) -> core::result::Result<(), &'static str> {
        if self.layout == layout && self.components == components {
            Ok(())
        } else {
            Err(Self::count(layout, components).1)
        }
    }

    pub(super) fn layout(&self) -> Layout {
        self.layout
    }

    pub(super) fn steps(&self) -> usize {
        match self.layout {
            Layout::Decorrelation => self.components + 1,
            Layout::Dependency => self.components.saturating_sub(1),
        }
    }

    /// The component that step `index` adjusts. A decorrelation takes them
    /// from the last to the first and then the last again, and a dependency
    /// transform in order, but for the first, which nothing changes.
    pub(super) fn target(&self, index: usize) -> usize {
        match self.layout {
            Layout::Decorrelation if index == self.components => self.components - 1,
            Layout::Decorrelation => self.components - 1 - index,
            Layout::Dependency => index + 1,
        }
    }

    fn step(&self, index: usize) -> Step<'_> {
        let target = self.target(index);
        let (start, length) = match self.layout {
            Layout::Decorrelation => (index * self.components, self.components),
            Layout::Dependency => (index * (index + 3) / 2, target + 1),
        };
        Step {
            target,
            elements: &self.elements[start..][..length],
        }
    }

    /// Extend `needed`, the components wanted from the transform, by those
    /// that they depend on, and return the steps that they need in order.
    pub(super) fn select(&self, needed: &mut Bits) -> Vec<u16> {
        let mut steps = Vec::new();
        for index in (0..self.steps()).rev() {
            if needed.contains(self.target(index)) {
                needed.extend(self.masks.row(index));
                steps.push(index as u16);
            }
        }
        steps.reverse();
        steps
    }

    /// The elements that `steps` read.
    pub(super) fn cost(&self, steps: &[u16]) -> u64 {
        steps
            .iter()
            .map(|index| self.step(usize::from(*index)).elements.len() as u64)
            .sum()
    }

    /// Apply `steps` (Equations J-4 and J-5, or J-14) to `run` samples of each
    /// component, in `rows` of `stride` samples. `largest` bounds every
    /// magnitude that they read.
    pub(super) fn apply(
        &self,
        steps: &[u16],
        rows: &mut [i64],
        stride: usize,
        run: usize,
        mut largest: u64,
        sums: &mut [i64],
    ) -> Result<()> {
        for index in steps {
            let index = usize::from(*index);
            let Step { target, elements } = self.step(index);
            let magnitude = self.magnitudes[index];
            let shift = elements[target].unsigned_abs().trailing_zeros();
            // Half of a divisor of one leaves the floor of an integer sum.
            let half = (1_i64 << shift) >> 1;
            let negate = elements[target] < 0;
            // A decorrelation subtracts the quotient and a dependency
            // transform adds it.
            let subtract = self.layout == Layout::Decorrelation;
            let fits = u128::from(magnitude) * u128::from(largest) + half.unsigned_abs() as u128
                <= u128::from(MAX_REVERSIBLE_MAGNITUDE);
            if fits {
                let sums = &mut sums[..run];
                sums.fill(half);
                for (component, element) in elements.iter().enumerate() {
                    if component != target && *element != 0 {
                        let row = &rows[component * stride..][..run];
                        for (sum, sample) in sums.iter_mut().zip(row) {
                            *sum += element * sample;
                        }
                    }
                }
                let row = &mut rows[target * stride..][..run];
                for (sample, sum) in row.iter_mut().zip(sums) {
                    let quotient = *sum >> shift;
                    let adjusted = *sample + if subtract { -quotient } else { quotient };
                    *sample = if negate { -adjusted } else { adjusted };
                }
            } else {
                for position in 0..run {
                    let mut sum = i128::from(half);
                    for (component, element) in elements.iter().enumerate() {
                        if component != target && *element != 0 {
                            sum += i128::from(*element)
                                * i128::from(rows[component * stride + position]);
                        }
                    }
                    let sample = &mut rows[target * stride + position];
                    let quotient = sum >> shift;
                    let adjusted =
                        i128::from(*sample) + if subtract { -quotient } else { quotient };
                    *sample = i64::try_from(if negate { -adjusted } else { adjusted })
                        .map_err(|_| reversible_overflow())?;
                }
            }
            largest = largest.max(largest_magnitude(&rows[target * stride..][..run])?);
        }
        Ok(())
    }
}
