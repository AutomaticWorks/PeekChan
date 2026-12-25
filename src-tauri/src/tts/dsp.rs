use std::f32::consts::PI;

/// Applies the optional Anime Voice DSP chain to mono `f32` PCM samples:
/// 1. Duration-preserving pitch shift (WSOLA overlap-add time-stretch + cubic resampling)
/// 2. Subtle high-shelf crisp brightness EQ (for youthful anime vocal presence)
/// 3. Gentle soft-clipping limiter so output never distorts
pub fn apply_anime_voice_dsp(
    samples: &[f32],
    sample_rate: u32,
    pitch_semitones: f32,
    enable_brightness: bool,
) -> Vec<f32> {
    if samples.is_empty() || sample_rate == 0 {
        return samples.to_vec();
    }

    let clamped_st = if pitch_semitones.is_finite() {
        pitch_semitones.clamp(-6.0, 6.0)
    } else {
        0.0
    };
    let pitch_active = clamped_st.abs() >= 0.05;
    let brightness_active = enable_brightness && clamped_st > 0.05;

    if !pitch_active && !brightness_active {
        return samples.to_vec();
    }

    let mut processed = if pitch_active {
        pitch_shift_preserve_duration(samples, sample_rate, clamped_st)
    } else {
        samples.to_vec()
    };

    if brightness_active {
        // Gentle high-shelf boost around 3.2 kHz (+1.5 to +2.8 dB proportional to pitch lift)
        let gain_db = (1.2 + clamped_st * 0.45).clamp(0.8, 2.8);
        apply_high_shelf_biquad(&mut processed, sample_rate as f32, 3200.0, gain_db, 0.707);
    }

    soft_limit(&mut processed);
    processed
}

/// Shifts pitch by `semitones` while preserving the original audio duration.
///
/// Strategy:
/// - Pitch factor `p = 2^(semitones / 12)`.
/// - First time-stretch by `p` using WSOLA (Waveform Similarity Overlap-Add) so
///   the stretched signal has length `N * p`.
/// - Then resample by `p` (stepping `p` input samples per output sample), which
///   raises pitch by `p` and restores exact original duration `N`!
pub fn pitch_shift_preserve_duration(
    input: &[f32],
    sample_rate: u32,
    semitones: f32,
) -> Vec<f32> {
    if input.len() < 256 || !semitones.is_finite() || semitones.abs() < 0.05 {
        return input.to_vec();
    }

    let pitch_factor = 2.0_f32.powf(semitones / 12.0);
    let stretched = wsola_time_stretch(input, sample_rate, pitch_factor);
    resample_cubic(&stretched, input.len())
}

/// WSOLA (Waveform Similarity Overlap-Add) time-stretcher.
/// `stretch_factor > 1.0` produces a longer signal; `< 1.0` produces a shorter signal.
fn wsola_time_stretch(input: &[f32], sample_rate: u32, stretch_factor: f32) -> Vec<f32> {
    // ~24ms Hann window works cleanly for speech fundamental frequencies (80Hz - 500Hz)
    let win_len = (((sample_rate as f32 * 0.024) as usize).max(256) / 2) * 2;
    let syn_hop = win_len / 2; // 50% overlap -> constant-overlap-add Hann sum == 1.0
    let ana_hop_f = syn_hop as f32 / stretch_factor;
    let search_radius = (syn_hop / 2).clamp(16, 256);

    if input.len() <= win_len + search_radius {
        return input.to_vec();
    }

    let out_len = ((input.len() as f32 * stretch_factor).round() as usize).max(win_len);
    let mut output = vec![0.0_f32; out_len + win_len];
    let mut norm = vec![0.0_f32; out_len + win_len];

    // Precompute periodic Hann window
    let window: Vec<f32> = (0..win_len)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / win_len as f32).cos()))
        .collect();

    // Copy first frame directly
    for i in 0..win_len {
        let w = window[i];
        output[i] += input[i] * w;
        norm[i] += w;
    }

    let mut out_pos = syn_hop;
    let mut prev_in_pos: usize = 0;
    let mut frame_idx: usize = 1;

    let max_start = input.len().saturating_sub(win_len) as isize;

    while out_pos < out_len {
        let ideal_in_pos = ((frame_idx as f32 * ana_hop_f).round() as isize).clamp(0, max_start);

        // Reference template: what naturally followed the previous selected grain
        let natural_next = prev_in_pos + syn_hop;
        let chosen_in_pos = if natural_next + syn_hop <= input.len() {
            let search_lo = (ideal_in_pos - search_radius as isize).max(0) as usize;
            let search_hi = (ideal_in_pos + search_radius as isize).min(max_start) as usize;

            let mut best_pos = ideal_in_pos.clamp(0, max_start) as usize;
            let mut best_corr = f32::NEG_INFINITY;

            // Coarse-to-fine search (step 2 then refine +/-1) keeps CPU usage negligible
            let mut cand = search_lo;
            while cand <= search_hi {
                let corr = cross_correlation(&input[natural_next..natural_next + syn_hop], &input[cand..cand + syn_hop]);
                if corr > best_corr {
                    best_corr = corr;
                    best_pos = cand;
                }
                cand += 2;
            }
            for offset in [-1_isize, 1] {
                let c = best_pos as isize + offset;
                if c >= search_lo as isize && c <= search_hi as isize {
                    let cu = c as usize;
                    let corr = cross_correlation(&input[natural_next..natural_next + syn_hop], &input[cu..cu + syn_hop]);
                    if corr > best_corr {
                        best_corr = corr;
                        best_pos = cu;
                    }
                }
            }
            best_pos
        } else {
            ideal_in_pos.clamp(0, max_start) as usize
        };

        for i in 0..win_len {
            let w = window[i];
            output[out_pos + i] += input[chosen_in_pos + i] * w;
            norm[out_pos + i] += w;
        }

        prev_in_pos = chosen_in_pos;
        out_pos += syn_hop;
        frame_idx += 1;
    }

    output.truncate(out_len);
    for (s, n) in output.iter_mut().zip(norm.iter()) {
        if *n > 1e-4 {
            *s /= *n;
        }
    }
    output
}

#[inline]
fn cross_correlation(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0_f32;
    let mut energy = 1e-8_f32;
    // Stride by 2 samples using fixed-size chunks so LLVM eliminates bounds checks and auto-vectorizes
    let len = a.len().min(b.len());
    let (a_chunks, a_rem) = a[..len].as_chunks::<2>();
    let (b_chunks, b_rem) = b[..len].as_chunks::<2>();
    for (&[av, _], &[bv, _]) in a_chunks.iter().zip(b_chunks.iter()) {
        dot += av * bv;
        energy += bv * bv;
    }
    if let (Some(&av), Some(&bv)) = (a_rem.first(), b_rem.first()) {
        dot += av * bv;
        energy += bv * bv;
    }
    dot / energy.sqrt()
}

/// Resamples `input` to `target_len` using Catmull-Rom cubic interpolation.
fn resample_cubic(input: &[f32], target_len: usize) -> Vec<f32> {
    if input.is_empty() || target_len == 0 {
        return Vec::new();
    }
    if input.len() == 1 {
        return vec![input[0]; target_len];
    }

    let mut out = Vec::with_capacity(target_len);
    let last_usize = input.len() - 1;
    let last_idx = last_usize as f64;
    let ratio = last_idx / (target_len.saturating_sub(1).max(1)) as f64;

    for i in 0..target_len {
        let pos = i as f64 * ratio;
        let idx = pos as usize;
        let t = (pos - idx as f64) as f32;

        // Fast branchless interior path covers >99.9% of audio samples without clamping
        let (p0, p1, p2, p3) = if idx >= 1 && idx + 2 <= last_usize {
            (input[idx - 1], input[idx], input[idx + 1], input[idx + 2])
        } else {
            let i_isize = idx as isize;
            (
                sample_clamped(input, i_isize - 1),
                sample_clamped(input, i_isize),
                sample_clamped(input, i_isize + 1),
                sample_clamped(input, i_isize + 2),
            )
        };

        let a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
        let a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let a2 = -0.5 * p0 + 0.5 * p2;
        let a3 = p1;

        out.push(((a0 * t + a1) * t + a2) * t + a3);
    }
    out
}

#[inline]
fn sample_clamped(buf: &[f32], idx: isize) -> f32 {
    let clamped = idx.clamp(0, (buf.len() - 1) as isize) as usize;
    buf[clamped]
}

/// Audio EQ Cookbook high-shelf biquad filter (in-place).
fn apply_high_shelf_biquad(
    samples: &mut [f32],
    sample_rate: f32,
    cutoff_hz: f32,
    gain_db: f32,
    slope_q: f32,
) {
    if cutoff_hz >= sample_rate * 0.45 {
        return;
    }
    let a = 10.0_f32.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * cutoff_hz / sample_rate;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2.0 * slope_q);
    let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

    let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
    let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0);
    let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
    let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
    let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0);
    let a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha;

    let nb0 = b0 / a0;
    let nb1 = b1 / a0;
    let nb2 = b2 / a0;
    let na1 = a1 / a0;
    let na2 = a2 / a0;

    let mut x1 = 0.0_f32;
    let mut x2 = 0.0_f32;
    let mut y1 = 0.0_f32;
    let mut y2 = 0.0_f32;

    for s in samples.iter_mut() {
        let x0 = *s;
        let y0 = nb0 * x0 + nb1 * x1 + nb2 * x2 - na1 * y1 - na2 * y2;
        x2 = x1;
        x1 = x0;
        y2 = y1;
        y1 = y0;
        *s = y0;
    }
}

/// Smooth C1-continuous soft-knee limiter keeping samples cleanly within `[-0.98, 0.98]`.
fn soft_limit(samples: &mut [f32]) {
    const KNEE: f32 = 0.85;
    const CEILING: f32 = 0.98;
    const HEADROOM: f32 = CEILING - KNEE;

    for s in samples.iter_mut() {
        if !s.is_finite() {
            *s = 0.0;
        } else if s.abs() > KNEE {
            let excess = (s.abs() - KNEE) / HEADROOM;
            *s = s.signum() * (KNEE + HEADROOM * excess.tanh());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq_hz: f32, sample_rate: u32, duration_secs: f32) -> Vec<f32> {
        let n = (sample_rate as f32 * duration_secs) as usize;
        (0..n)
            .map(|i| 0.5 * (2.0 * PI * freq_hz * i as f32 / sample_rate as f32).sin())
            .collect()
    }

    #[test]
    fn bypasses_when_pitch_is_zero() {
        let wave = sine_wave(220.0, 24000, 0.2);
        let out = apply_anime_voice_dsp(&wave, 24000, 0.0, true);
        assert_eq!(out, wave);
    }

    #[test]
    fn pitch_shift_preserves_duration_and_stays_bounded() {
        let wave = sine_wave(260.0, 24000, 0.4);
        let shifted = apply_anime_voice_dsp(&wave, 24000, 1.5, true);
        assert_eq!(shifted.len(), wave.len());
        let max_amp = shifted.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(max_amp > 0.1 && max_amp <= 1.0, "max_amp={}", max_amp);
        assert!(shifted.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn pitch_shift_raises_zero_crossing_frequency() {
        let sr = 24000;
        let wave = sine_wave(220.0, sr, 0.5);
        let shifted = pitch_shift_preserve_duration(&wave, sr, 4.0); // +4 semitones (~1.26x freq)

        let zc = |buf: &[f32]| -> usize {
            buf.windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count()
        };
        let orig_zc = zc(&wave[1200..wave.len() - 1200]);
        let shifted_zc = zc(&shifted[1200..shifted.len() - 1200]);
        assert!(
            shifted_zc > orig_zc,
            "Expected higher frequency after +4st shift: orig={} shifted={}",
            orig_zc,
            shifted_zc
        );
    }

    #[test]
    fn soft_limiter_is_continuous_monotonic_and_bounded() {
        let mut ramp: Vec<f32> = (-200..=200).map(|i| i as f32 * 0.01).collect();
        soft_limit(&mut ramp);

        for w in ramp.windows(2) {
            assert!(
                w[1] >= w[0],
                "soft_limit must be monotonic: {} followed by {}",
                w[0],
                w[1]
            );
            assert!(
                (w[1] - w[0]) <= 0.011,
                "soft_limit discontinuity detected: {} -> {}",
                w[0],
                w[1]
            );
        }

        // Specifically verify no jump across +/-0.85 knee
        let mut knee = vec![-0.851, -0.85, -0.849, 0.849, 0.85, 0.851, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        soft_limit(&mut knee);
        assert!((knee[0] - knee[1]).abs() < 0.002);
        assert!((knee[4] - knee[5]).abs() < 0.002);
        assert!(knee.iter().all(|s| s.is_finite() && s.abs() <= 0.98));
        assert_eq!(knee[6], 0.0);
        assert_eq!(knee[7], 0.0);
        assert_eq!(knee[8], 0.0);
    }

    #[test]
    fn wsola_preserves_tail_energy_without_silence_dropout() {
        let sr = 24_000;
        let wave = sine_wave(260.0, sr, 0.3);

        for st in [4.0_f32, 6.0, -4.0] {
            let shifted = pitch_shift_preserve_duration(&wave, sr, st);
            assert_eq!(shifted.len(), wave.len());
            // Last 300 samples (~12.5ms) should still have active signal, not dead zero tail
            let tail = &shifted[shifted.len() - 300..];
            let tail_rms = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
            assert!(
                tail_rms > 0.1,
                "Expected active tail energy for {}st shift, got rms={}",
                st,
                tail_rms
            );
        }
    }

    #[test]
    fn handles_non_finite_pitch_gracefully() {
        let wave = sine_wave(220.0, 24_000, 0.1);
        let out_nan = apply_anime_voice_dsp(&wave, 24_000, f32::NAN, true);
        assert_eq!(out_nan, wave);
        let out_inf = apply_anime_voice_dsp(&wave, 24_000, f32::INFINITY, true);
        assert_eq!(out_inf, wave);
    }
}
