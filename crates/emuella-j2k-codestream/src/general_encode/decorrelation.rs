//! Arrays derived from an image: those of the Karhunen-Loeve transform, which
//! leaves its components without correlation, for
//! [`GeneralEncodeComponentStage`](super::GeneralEncodeComponentStage).
//!
//! The statistics are sums of whole numbers, so that neither the number of
//! threads nor the machine has a say in them. The eigenvectors of the
//! covariances come from Jacobi's method: rotations of two components at a
//! time until none has any covariance left with another.

use alloc::vec::Vec;

use super::{
    Execution, GeneralEncodeArray, GeneralEncodeComponentCollection, GeneralEncodeControl,
    GeneralEncodeError, GeneralEncodeImage, GeneralEncodeOptions, GeneralEncodePart2, Rect, Result,
    Source, Store, check_grid, check_limit, check_plane, check_plane_samples, invalid,
    load_samples, reserve, share, to_usize,
};

/// The most components that are taken together.
const MAX_COMPONENTS: usize = 256;
/// Samples of each component that are read at a time, but at least a row.
const STRIP: u64 = 1 << 14;
/// The products of samples of 27 bits whose sum 64 bits hold.
const RUN: usize = 1 << 10;
/// Rounds of Jacobi's method. It is done after about ten.
const MAX_ROUNDS: usize = 40;
/// The covariance, as a fraction of all variance, that rounding leaves.
const NO_COVARIANCE: f64 = 1.0 / (1_u64 << 50) as f64;

/// The arrays that make components of an image from ones without correlation,
/// by [`decorrelation`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct GeneralEncodeDecorrelation {
    /// The weights, for each component of the image in turn, of each of the
    /// decorrelated ones. Its columns are at right angles and of length one,
    /// but for the rounding to 32 bits.
    pub array: Vec<f32>,
    /// The mean of each component of the image.
    pub offsets: Vec<f32>,
    /// The variance of each decorrelated component, those left out too, from
    /// the largest to the smallest.
    pub variances: Vec<f64>,
}

impl GeneralEncodeDecorrelation {
    /// The collection that makes `outputs` of `inputs` with these arrays.
    /// There must be as many of each as there are decorrelated components and
    /// components of the image in the arrays.
    #[must_use]
    pub fn collection<'a>(
        &'a self,
        inputs: &'a [u16],
        outputs: &'a [u16],
    ) -> GeneralEncodeComponentCollection<'a> {
        GeneralEncodeComponentCollection::new(inputs, outputs)
            .with_array(GeneralEncodeArray::Float32(&self.array))
            .with_offsets(GeneralEncodeArray::Float32(&self.offsets))
    }
}

/// Derive the arrays that decorrelate up to 256 components of `image`, keeping
/// the `kept` decorrelated ones of most variance.
///
/// `components` are indices of components that share their sampling, each once.
/// Their samples count as `part2` makes them: after any point transform. Its
/// other extensions have no effect. All samples are read, which takes a
/// multiplication for each pair of components at each position.
///
/// Keeping fewer components than there are leaves the error of those left out in
/// the image, whatever the steps: the sum of their variances is that of the
/// mean squared errors.
///
/// # Errors
/// [`GeneralEncodeError::InvalidParameter`] for `components` or `kept` as above
/// and for planes that an encode refuses, and otherwise as
/// [`encode_with_control`](super::encode_with_control).
pub fn decorrelation(
    image: &GeneralEncodeImage<'_>,
    part2: &GeneralEncodePart2<'_>,
    components: &[u16],
    kept: usize,
    control: &GeneralEncodeControl<'_>,
) -> Result<GeneralEncodeDecorrelation> {
    let execution = Execution::new(control)?;
    let options = GeneralEncodeOptions::default();
    // A DC offset would move the means, and the samples beyond 27 bits.
    let part2 = &GeneralEncodePart2 {
        dc_offsets: None,
        ..*part2
    };
    let grid = check_grid(image, &options)?;
    if components.is_empty() {
        return Err(invalid("components", "there must be a component"));
    }
    check_limit(
        "decorrelated components",
        components.len() as u64,
        MAX_COMPONENTS as u64,
    )?;
    if !(1..=components.len()).contains(&kept) {
        return Err(invalid(
            "kept",
            "one component must be kept, and at most as many as there are",
        ));
    }
    let mut sources = Vec::new();
    reserve(&mut sources, components.len())?;
    for (place, &index) in components.iter().enumerate() {
        let Some(component) = image.components.get(usize::from(index)) else {
            return Err(invalid("components", "the image has no such component"));
        };
        if components[..place].contains(&index) {
            return Err(invalid("components", "a component must be named once"));
        }
        // The bounds that keep the sums below within 128 bits.
        part2.check_point_transform(index, image)?;
        let coded = part2.coded(index, image, &options);
        let bits = coded.depth.bits_per_sample;
        let whole = check_plane(index, component, bits, false, &grid)?;
        check_plane_samples(index, component, whole)?;
        if component.separation() != image.components[usize::from(components[0])].separation() {
            return Err(invalid(
                "components",
                "components that are decorrelated together must share their sampling",
            ));
        }
        sources.push(Source {
            index,
            component,
            coded,
            rect: whole,
            whole,
        });
    }
    let totals = match Totals::new(&sources, &execution, execution.threads) {
        // As in an encode, one thread decides what goes wrong.
        Err(error) if error != GeneralEncodeError::Cancelled && execution.threads > 1 => {
            Totals::new(&sources, &execution, 1)?
        }
        totals => totals?,
    };
    let count = components.len();
    let samples = sources[0].whole.width() * sources[0].whole.height();
    let (means, mut covariances) = totals.covariances(samples, &execution)?;
    let (mut vectors, mut order) = (Store::new(&execution), Vec::new());
    vectors.room(count * count)?;
    vectors.resize(count * count, 0.0);
    diagonalise(&mut covariances, &mut vectors, count, &execution)?;
    reserve(&mut order, count)?;
    order.extend(0..count);
    let variance = |own: usize| covariances[own * count + own].max(0.0);
    order.sort_unstable_by(|&one, &other| {
        let descending = variance(other).total_cmp(&variance(one));
        descending.then(one.cmp(&other))
    });
    let mut found = GeneralEncodeDecorrelation {
        array: Vec::new(),
        offsets: Vec::new(),
        variances: Vec::new(),
    };
    reserve(&mut found.variances, count)?;
    found
        .variances
        .extend(order.iter().map(|&own| variance(own)));
    reserve(&mut found.offsets, count)?;
    found
        .offsets
        .extend(sources.iter().zip(&means).map(|(source, mean)| {
            // The samples are read less the level shift of Part 1.
            let shift = if source.coded.depth.signed {
                0.0
            } else {
                source.coded.depth.half() as f64
            };
            (mean + shift) as f32
        }));
    reserve(&mut found.array, count * kept)?;
    found.array.resize(count * kept, 0.0);
    for (column, &own) in order.iter().take(kept).enumerate() {
        let vector = &vectors[own * count..][..count];
        // Either sign is an eigenvector. Its largest element is made positive.
        let largest = vector.iter().fold(0.0_f64, |largest, value| {
            if value.max(-value) > largest.max(-largest) {
                *value
            } else {
                largest
            }
        });
        let sign = if largest < 0.0 { -1.0 } else { 1.0 };
        for (row, value) in vector.iter().enumerate() {
            found.array[row * kept + column] = (sign * value) as f32;
        }
    }
    Ok(found)
}

/// The sums of each component's samples and of the products of each pair.
struct Totals<'e> {
    sums: Store<'e, i128>,
    /// The products of a component with itself and those before it.
    products: Store<'e, i128>,
    /// The components in the strip that is being added.
    planes: Vec<Vec<i32>>,
}

impl<'e> Totals<'e> {
    fn empty(count: usize, execution: &'e Execution<'e>) -> Result<Self> {
        let mut totals = Self {
            sums: Store::new(execution),
            products: Store::new(execution),
            planes: Vec::new(),
        };
        totals.sums.room(count)?;
        totals.sums.resize(count, 0);
        let pairs = count * (count + 1) / 2;
        totals.products.room(pairs)?;
        totals.products.resize(pairs, 0);
        reserve(&mut totals.planes, count)?;
        Ok(totals)
    }

    fn new(sources: &[Source<'_>], execution: &'e Execution<'e>, threads: usize) -> Result<Self> {
        let whole = sources[0].whole;
        let rows = (STRIP / whole.width()).max(1);
        let strips = to_usize(whole.height().div_ceil(rows))?;
        let samples = to_usize(rows.min(whole.height()) * whole.width())?;
        let bytes = samples
            .checked_mul(4 * sources.len())
            .ok_or(GeneralEncodeError::SizeOverflow)?;
        let mut workers = Vec::new();
        reserve(&mut workers, threads.min(strips))?;
        let mut held = Vec::new();
        reserve(&mut held, threads.min(strips))?;
        for number in 0..threads.min(strips) {
            let room = execution
                .hold(bytes)
                .and_then(|charge| Ok((charge, Self::empty(sources.len(), execution)?)));
            match room {
                Ok((charge, worker)) => {
                    held.push(charge);
                    workers.push(worker);
                }
                Err(error) if number == 0 => return Err(error),
                Err(_) => break,
            }
        }
        share(&mut workers, strips, |worker, queue| {
            while let Some(strip) = queue.take() {
                let y0 = whole.y0 + strip as u64 * rows;
                let rect = Rect {
                    y0,
                    y1: whole.y1.min(y0 + rows),
                    ..whole
                };
                worker.add(sources, rect, execution)?;
            }
            Ok(())
        })?;
        let mut workers = workers.into_iter();
        let mut totals = workers.next().ok_or(GeneralEncodeError::Internal {
            message: "no thread took the statistics",
        })?;
        for worker in workers {
            for (sum, own) in totals.sums.iter_mut().zip(&*worker.sums) {
                *sum += own;
            }
            for (sum, own) in totals.products.iter_mut().zip(&*worker.products) {
                *sum += own;
            }
        }
        Ok(totals)
    }

    fn add(&mut self, sources: &[Source<'_>], rect: Rect, execution: &Execution<'_>) -> Result<()> {
        self.planes.clear();
        for source in sources {
            execution.check()?;
            self.planes.push(load_samples(
                &Source {
                    index: source.index,
                    component: source.component,
                    coded: source.coded,
                    rect,
                    whole: source.whole,
                },
                execution,
            )?);
        }
        let mut products = self.products.iter_mut();
        for (own, plane) in self.planes.iter().enumerate() {
            execution.check()?;
            self.sums[own] += plane.iter().map(|value| i128::from(*value)).sum::<i128>();
            for (other, product) in self.planes[..=own].iter().zip(&mut products) {
                for (ones, others) in plane.chunks(RUN).zip(other.chunks(RUN)) {
                    let sum: i64 = ones
                        .iter()
                        .zip(others)
                        .map(|(one, other)| i64::from(*one) * i64::from(*other))
                        .sum();
                    *product += i128::from(sum);
                }
            }
        }
        Ok(())
    }

    /// The means, and the covariances in rows.
    fn covariances(
        &self,
        samples: u64,
        execution: &'e Execution<'e>,
    ) -> Result<(Vec<f64>, Store<'e, f64>)> {
        let count = self.sums.len();
        let number = i128::from(samples);
        // Whole numbers near the means go first, while the sums are exact, and
        // then what is left of the means.
        let near = |sum: i128| sum.div_euclid(number);
        let left = |sum: i128| sum.rem_euclid(number) as f64 / samples as f64;
        let mut means = Vec::new();
        reserve(&mut means, count)?;
        means.extend(self.sums.iter().map(|&sum| near(sum) as f64 + left(sum)));
        let mut covariances = Store::new(execution);
        covariances.room(count * count)?;
        covariances.resize(count * count, 0.0);
        let mut products = self.products.iter();
        for (row, &one) in self.sums.iter().enumerate() {
            for ((column, &other), product) in
                self.sums[..=row].iter().enumerate().zip(&mut products)
            {
                let central = product - near(one) * other - near(other) * one
                    + number * near(one) * near(other);
                let value = central as f64 / samples as f64 - left(one) * left(other);
                covariances[row * count + column] = value;
                covariances[column * count + row] = value;
            }
        }
        Ok((means, covariances))
    }
}

/// Rotate a symmetric matrix of `count` rows until its diagonal has its
/// eigenvalues, and make the rows of `vectors` its eigenvectors.
fn diagonalise(
    matrix: &mut [f64],
    vectors: &mut [f64],
    count: usize,
    execution: &Execution<'_>,
) -> Result<()> {
    let total: f64 = (0..count).map(|own| matrix[own * count + own]).sum();
    let least = total * NO_COVARIANCE;
    for own in 0..count {
        vectors[own * count + own] = 1.0;
    }
    for _ in 0..MAX_ROUNDS {
        let mut turned = false;
        for one in 0..count {
            execution.check()?;
            for other in one + 1..count {
                let covariance = matrix[one * count + other];
                if covariance.max(-covariance) <= least {
                    continue;
                }
                turned = true;
                // The smaller of the two turns that leave no covariance.
                let (first, second) = (matrix[one * count + one], matrix[other * count + other]);
                let half = (second - first) / (2.0 * covariance);
                let root = square_root(half * half + 1.0);
                let tangent = if half < 0.0 {
                    1.0 / (half - root)
                } else {
                    1.0 / (half + root)
                };
                let cosine = 1.0 / square_root(tangent * tangent + 1.0);
                let sine = tangent * cosine;
                turn_rows(matrix, count, (one, other), (cosine, sine));
                for row in matrix.chunks_mut(count) {
                    let (a, b) = (row[one], row[other]);
                    row[one] = cosine * a - sine * b;
                    row[other] = sine * a + cosine * b;
                }
                matrix[one * count + other] = 0.0;
                matrix[other * count + one] = 0.0;
                turn_rows(vectors, count, (one, other), (cosine, sine));
            }
        }
        if !turned {
            break;
        }
    }
    Ok(())
}

/// Turn two rows, of which `one` is the earlier.
fn turn_rows(
    matrix: &mut [f64],
    count: usize,
    (one, other): (usize, usize),
    (cosine, sine): (f64, f64),
) {
    let (before, after) = matrix.split_at_mut(other * count);
    let ones = before[one * count..].iter_mut();
    for (a, b) in ones.zip(&mut after[..count]) {
        (*a, *b) = (cosine * *a - sine * *b, sine * *a + cosine * *b);
    }
}

/// The square root of a number of at least one, which `core` lacks, by
/// Newton's method from a value within a tenth of it.
fn square_root(value: f64) -> f64 {
    let mut root = f64::from_bits((value.to_bits() >> 1) + (0x3ff << 51));
    for _ in 0..5 {
        root = 0.5 * (root + value / root);
    }
    root
}

#[cfg(test)]
mod tests;
