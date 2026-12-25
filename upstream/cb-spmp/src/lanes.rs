//! Four voices in one vector.
//!
//! Every number of the four-voice engine ([`crate::bank`]) is a [`Simd`]: four `f64` lanes, one per
//! voice. A frequency law or a feedback network is written once, for any `Simd`, and compiled for
//! AVX2, NEON and plain Rust; the engine picks the best one that the machine has.

use std::ops::{Add, Div, Mul, Sub};

/// One number for each of the four voices.
pub type Four = [f64; 4];

/// Four `f64` lanes, one per voice.
///
/// `+`, `-`, `*` and `/` work lane by lane, so nothing that one voice does reaches another. The
/// trait is sealed: it is there to be used in [`Law`](crate::bank::Law) and
/// [`Network`](crate::bank::Network), and only this crate implements it.
///
/// Write the arithmetic out, or put it in functions marked `#[inline(always)]`: a closure or function
/// that the compiler does not inline is compiled without the vector instructions, and is slow.
pub trait Simd:
    sealed::Sealed + Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    /// A yes or no for each lane.
    type Mask: Copy;

    /// The four lanes of `x`.
    fn new(x: Four) -> Self;
    /// `x` in every lane.
    fn splat(x: f64) -> Self;
    /// The lanes, for arithmetic that this trait does not have.
    fn to_array(self) -> Four;
    /// `self · b + c`
    fn mul_add(self, b: Self, c: Self) -> Self;
    /// `c − self · b`
    fn neg_mul_add(self, b: Self, c: Self) -> Self;
    /// The smaller of each lane.
    fn min(self, b: Self) -> Self;
    /// The larger of each lane.
    fn max(self, b: Self) -> Self;
    /// Magnitudes.
    fn abs(self) -> Self;
    /// The largest integer that is not above.
    fn floor(self) -> Self;
    /// `self < b`; no for a NaN.
    fn below(self, b: Self) -> Self::Mask;
    /// `self <= b`; no for a NaN.
    fn at_most(self, b: Self) -> Self::Mask;
    /// Lanes of `a` where the mask says yes, others of `b`.
    fn pick(mask: Self::Mask, a: Self, b: Self) -> Self;
    /// Both masks say yes.
    fn both(a: Self::Mask, b: Self::Mask) -> Self::Mask;
    /// One of the masks says yes.
    fn either(a: Self::Mask, b: Self::Mask) -> Self::Mask;
    /// A bit for each lane, lane 0 the lowest.
    fn bits(mask: Self::Mask) -> u32;

    /// The lanes of several vectors.
    #[doc(hidden)]
    #[cfg_attr(optimised, inline(always))]
    fn to_arrays<const N: usize>(all: &[Self; N]) -> [Four; N] {
        let mut out = [[0.0; 4]; N];
        for i in 0..N {
            out[i] = all[i].to_array();
        }
        out
    }

    /// `sin 2πx`, to about one unit in the last place.
    ///
    /// The argument is reduced in cycles, which is exact, to `y` within a quarter turn of 0. There `sin 2πy`
    /// is `y P(y²)`, with the polynomial of least error among those of its degree: 5.4e-17, nearly all of it
    /// from rounding the first coefficient, 2π.
    #[cfg_attr(optimised, inline(always))]
    fn sin_cycles(self) -> Self {
        const ROUND: f64 = 6_755_399_441_055_744.0; // 1.5·2^52: adding it rounds to an integer
        const P: [f64; 9] = [
            0.100_714_943_778_441_28,
            -0.717_685_441_210_413_4,
            3.819_922_805_319_534_7,
            -15.094_641_369_137_236,
            42.058_693_915_280_73,
            -76.705_859_752_634_61,
            81.605_249_276_071_72,
            -41.341_702_240_399_75,
            std::f64::consts::TAU,
        ];
        let half = Self::splat(0.5);
        let y = self - ((self + Self::splat(ROUND)) - Self::splat(ROUND));
        // past a quarter turn the sine comes back: y → ±½ − y
        let y = y.min(half - y);
        let y = y.max(Self::splat(-0.5) - y);
        let y2 = y * y;
        let mut p = Self::splat(P[0]);
        for c in &P[1..] {
            p = p.mul_add(y2, Self::splat(*c));
        }
        p * y
    }
}

mod sealed {
    pub trait Sealed {}
}

/// Work for the best vectors this machine has.
///
/// `run`, and everything it calls that computes, has to be inlined: only then does it become part of
/// the function that has the vector instructions.
pub(crate) trait Job {
    type Output;
    fn run<S: Simd>(self) -> Self::Output;
}

/// Does a [`Job`]. This is the only place that chooses between the backends.
#[inline]
pub(crate) fn run<J: Job>(job: J) -> J::Output {
    if crate::simd::scalar_forced() {
        return on_any(job);
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        #[target_feature(enable = "avx2,fma")]
        fn on_avx2<J: Job>(job: J) -> J::Output {
            job.run::<avx::Avx>()
        }
        /// The same instructions, but 32 registers for them instead of 16.
        #[target_feature(enable = "avx2,fma,avx512f,avx512vl")]
        fn on_avx512<J: Job>(job: J) -> J::Output {
            job.run::<avx::Avx>()
        }
        if std::arch::is_x86_feature_detected!("avx512f") && std::arch::is_x86_feature_detected!("avx512vl") {
            // SAFETY: the CPU has all four features.
            return unsafe { on_avx512(job) };
        }
        // SAFETY: the CPU has both features.
        return unsafe { on_avx2(job) };
    }
    #[cfg(target_arch = "aarch64")]
    return job.run::<neon::Neon>();
    #[cfg(not(target_arch = "aarch64"))]
    on_any(job)
}

#[inline(never)]
fn on_any<J: Job>(job: J) -> J::Output {
    job.run::<portable::Portable>()
}

/// Portable backend. Multiply-adds are not fused: without hardware support that is a library call.
mod portable {
    use super::{Add, Div, Four, Mul, Simd, Sub, sealed::Sealed};

    #[derive(Clone, Copy)]
    pub(super) struct Portable(Four);

    impl Sealed for Portable {}

    macro_rules! ops {
        ($($trait:ident $method:ident $op:tt),+) => {$(
            impl $trait for Portable {
                type Output = Self;
                #[inline(always)]
                #[allow(clippy::assign_op_pattern)] // its fix would write one operator into all four
                fn $method(mut self, rhs: Self) -> Self {
                    for i in 0..4 {
                        self.0[i] = self.0[i] $op rhs.0[i];
                    }
                    self
                }
            }
        )+};
    }
    ops!(Add add +, Sub sub -, Mul mul *, Div div /);

    impl Simd for Portable {
        type Mask = [bool; 4];

        #[inline(always)]
        fn new(x: Four) -> Self {
            Self(x)
        }
        #[inline(always)]
        fn splat(x: f64) -> Self {
            Self([x; 4])
        }
        #[inline(always)]
        fn to_array(self) -> Four {
            self.0
        }
        #[inline(always)]
        fn mul_add(self, b: Self, c: Self) -> Self {
            self * b + c
        }
        #[inline(always)]
        fn neg_mul_add(self, b: Self, c: Self) -> Self {
            c - self * b
        }
        #[inline(always)]
        fn min(self, b: Self) -> Self {
            Self([0, 1, 2, 3].map(|i| if self.0[i] < b.0[i] { self.0[i] } else { b.0[i] }))
        }
        #[inline(always)]
        fn max(self, b: Self) -> Self {
            Self([0, 1, 2, 3].map(|i| if self.0[i] > b.0[i] { self.0[i] } else { b.0[i] }))
        }
        #[inline(always)]
        fn abs(self) -> Self {
            Self(self.0.map(f64::abs))
        }
        #[inline(always)]
        fn floor(self) -> Self {
            Self(self.0.map(f64::floor))
        }
        #[inline(always)]
        fn below(self, b: Self) -> Self::Mask {
            [0, 1, 2, 3].map(|i| self.0[i] < b.0[i])
        }
        #[inline(always)]
        fn at_most(self, b: Self) -> Self::Mask {
            [0, 1, 2, 3].map(|i| self.0[i] <= b.0[i])
        }
        #[inline(always)]
        fn pick(mask: Self::Mask, a: Self, b: Self) -> Self {
            Self([0, 1, 2, 3].map(|i| if mask[i] { a.0[i] } else { b.0[i] }))
        }
        #[inline(always)]
        fn both(a: Self::Mask, b: Self::Mask) -> Self::Mask {
            [0, 1, 2, 3].map(|i| a[i] & b[i])
        }
        #[inline(always)]
        fn either(a: Self::Mask, b: Self::Mask) -> Self::Mask {
            [0, 1, 2, 3].map(|i| a[i] | b[i])
        }
        #[inline(always)]
        fn bits(mask: Self::Mask) -> u32 {
            u32::from(mask[0]) | u32::from(mask[1]) << 1 | u32::from(mask[2]) << 2 | u32::from(mask[3]) << 3
        }
    }
}

/// Implements the operators with intrinsics.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
macro_rules! intrinsic_ops {
    ($type:ident, $($trait:ident $method:ident ($a:ident, $b:ident) $body:expr),+) => {$(
        impl $trait for $type {
            type Output = Self;
            #[inline(always)]
            fn $method(self, rhs: Self) -> Self {
                let ($a, $b) = (self, rhs);
                // SAFETY: values of this type exist only where its instructions do (module docs).
                unsafe { $body }
            }
        }
    )+};
}

/// AVX2 and FMA.
///
/// Its values are created only inside [`run`]'s inner functions, which are called after the CPU has
/// been checked. That is what every `unsafe` block here relies on.
#[cfg(target_arch = "x86_64")]
mod avx {
    #[allow(clippy::wildcard_imports)]
    use std::arch::x86_64::*;

    use super::{Add, Div, Four, Mul, Simd, Sub, sealed::Sealed};

    #[derive(Clone, Copy)]
    pub(super) struct Avx(__m256d);

    impl Sealed for Avx {}

    intrinsic_ops!(Avx,
        Add add (a, b) Self(_mm256_add_pd(a.0, b.0)),
        Sub sub (a, b) Self(_mm256_sub_pd(a.0, b.0)),
        Mul mul (a, b) Self(_mm256_mul_pd(a.0, b.0)),
        Div div (a, b) Self(_mm256_div_pd(a.0, b.0)));

    // SAFETY of every block below: see the module docs. No intrinsic here takes a pointer except the
    // unaligned load and store of a four-element array.
    impl Simd for Avx {
        type Mask = __m256d;

        #[inline(always)]
        fn new(x: Four) -> Self {
            Self(unsafe { _mm256_loadu_pd(x.as_ptr()) })
        }
        #[inline(always)]
        fn splat(x: f64) -> Self {
            Self(unsafe { _mm256_set1_pd(x) })
        }
        #[inline(always)]
        fn to_array(self) -> Four {
            let mut out = [0.0; 4];
            unsafe { _mm256_storeu_pd(out.as_mut_ptr(), self.0) };
            out
        }
        #[inline(always)]
        fn mul_add(self, b: Self, c: Self) -> Self {
            Self(unsafe { _mm256_fmadd_pd(self.0, b.0, c.0) })
        }
        #[inline(always)]
        fn neg_mul_add(self, b: Self, c: Self) -> Self {
            Self(unsafe { _mm256_fnmadd_pd(self.0, b.0, c.0) })
        }
        #[inline(always)]
        fn min(self, b: Self) -> Self {
            Self(unsafe { _mm256_min_pd(self.0, b.0) })
        }
        #[inline(always)]
        fn max(self, b: Self) -> Self {
            Self(unsafe { _mm256_max_pd(self.0, b.0) })
        }
        #[inline(always)]
        fn abs(self) -> Self {
            Self(unsafe { _mm256_andnot_pd(_mm256_set1_pd(-0.0), self.0) })
        }
        #[inline(always)]
        fn floor(self) -> Self {
            Self(unsafe { _mm256_floor_pd(self.0) })
        }
        #[inline(always)]
        fn below(self, b: Self) -> Self::Mask {
            unsafe { _mm256_cmp_pd::<_CMP_LT_OQ>(self.0, b.0) }
        }
        #[inline(always)]
        fn at_most(self, b: Self) -> Self::Mask {
            unsafe { _mm256_cmp_pd::<_CMP_LE_OQ>(self.0, b.0) }
        }
        #[inline(always)]
        fn pick(mask: Self::Mask, a: Self, b: Self) -> Self {
            Self(unsafe { _mm256_blendv_pd(b.0, a.0, mask) })
        }
        #[inline(always)]
        fn both(a: Self::Mask, b: Self::Mask) -> Self::Mask {
            unsafe { _mm256_and_pd(a, b) }
        }
        #[inline(always)]
        fn either(a: Self::Mask, b: Self::Mask) -> Self::Mask {
            unsafe { _mm256_or_pd(a, b) }
        }
        #[inline(always)]
        fn bits(mask: Self::Mask) -> u32 {
            unsafe { _mm256_movemask_pd(mask) }.cast_unsigned()
        }
    }
}

/// NEON, which every aarch64 CPU has: two vectors of two.
#[cfg(target_arch = "aarch64")]
mod neon {
    #[allow(clippy::wildcard_imports)]
    use std::arch::aarch64::*;

    use super::{Add, Div, Four, Mul, Simd, Sub, sealed::Sealed};

    #[derive(Clone, Copy)]
    pub(super) struct Neon(float64x2_t, float64x2_t);

    impl Sealed for Neon {}

    intrinsic_ops!(Neon,
        Add add (a, b) Self(vaddq_f64(a.0, b.0), vaddq_f64(a.1, b.1)),
        Sub sub (a, b) Self(vsubq_f64(a.0, b.0), vsubq_f64(a.1, b.1)),
        Mul mul (a, b) Self(vmulq_f64(a.0, b.0), vmulq_f64(a.1, b.1)),
        Div div (a, b) Self(vdivq_f64(a.0, b.0), vdivq_f64(a.1, b.1)));

    // SAFETY of every block below: NEON is part of the aarch64 baseline. No intrinsic here takes a
    // pointer except the loads and stores of a four-element array.
    impl Simd for Neon {
        type Mask = (uint64x2_t, uint64x2_t);

        #[inline(always)]
        fn new(x: Four) -> Self {
            unsafe { Self(vld1q_f64(x.as_ptr()), vld1q_f64(x.as_ptr().add(2))) }
        }
        #[inline(always)]
        fn splat(x: f64) -> Self {
            unsafe { Self(vdupq_n_f64(x), vdupq_n_f64(x)) }
        }
        #[inline(always)]
        fn to_array(self) -> Four {
            let mut out = [0.0; 4];
            unsafe {
                vst1q_f64(out.as_mut_ptr(), self.0);
                vst1q_f64(out.as_mut_ptr().add(2), self.1);
            }
            out
        }
        #[inline(always)]
        fn mul_add(self, b: Self, c: Self) -> Self {
            unsafe { Self(vfmaq_f64(c.0, self.0, b.0), vfmaq_f64(c.1, self.1, b.1)) }
        }
        #[inline(always)]
        fn neg_mul_add(self, b: Self, c: Self) -> Self {
            unsafe { Self(vfmsq_f64(c.0, self.0, b.0), vfmsq_f64(c.1, self.1, b.1)) }
        }
        #[inline(always)]
        fn min(self, b: Self) -> Self {
            Self::pick(self.below(b), self, b)
        }
        #[inline(always)]
        fn max(self, b: Self) -> Self {
            Self::pick(b.below(self), self, b)
        }
        #[inline(always)]
        fn abs(self) -> Self {
            unsafe { Self(vabsq_f64(self.0), vabsq_f64(self.1)) }
        }
        #[inline(always)]
        fn floor(self) -> Self {
            unsafe { Self(vrndmq_f64(self.0), vrndmq_f64(self.1)) }
        }
        #[inline(always)]
        fn below(self, b: Self) -> Self::Mask {
            unsafe { (vcltq_f64(self.0, b.0), vcltq_f64(self.1, b.1)) }
        }
        #[inline(always)]
        fn at_most(self, b: Self) -> Self::Mask {
            unsafe { (vcleq_f64(self.0, b.0), vcleq_f64(self.1, b.1)) }
        }
        #[inline(always)]
        fn pick(mask: Self::Mask, a: Self, b: Self) -> Self {
            unsafe { Self(vbslq_f64(mask.0, a.0, b.0), vbslq_f64(mask.1, a.1, b.1)) }
        }
        #[inline(always)]
        fn both(a: Self::Mask, b: Self::Mask) -> Self::Mask {
            unsafe { (vandq_u64(a.0, b.0), vandq_u64(a.1, b.1)) }
        }
        #[inline(always)]
        fn either(a: Self::Mask, b: Self::Mask) -> Self::Mask {
            unsafe { (vorrq_u64(a.0, b.0), vorrq_u64(a.1, b.1)) }
        }
        #[inline(always)]
        fn bits(mask: Self::Mask) -> u32 {
            unsafe {
                // one bit of each lane, moved to its place, then added up
                let low = vandq_u64(mask.0, vcombine_u64(vcreate_u64(1), vcreate_u64(2)));
                let high = vandq_u64(mask.1, vcombine_u64(vcreate_u64(4), vcreate_u64(8)));
                #[allow(clippy::cast_possible_truncation)] // at most 15
                {
                    vaddvq_u64(vaddq_u64(low, high)) as u32
                }
            }
        }
    }
}
