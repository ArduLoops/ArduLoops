// Model list prices for a turn on the user's own key, USD per 1M tokens.
// The same rates as arduloops-api/src/prices.ts, which prices Cloud turns: change both together.
// Gemini: https://ai.google.dev/gemini-api/docs/pricing; Anthropic: https://docs.anthropic.com/en/about-claude/pricing
// OpenAI and xAI: models.dev. Checked 2026-12-04.

#[derive(Clone, Copy, Debug, PartialEq)]
struct PriceBand {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
}

struct ModelPrice {
    base: PriceBand,
    /// Prompts of at least this many input tokens use `long`.
    long_from: u64,
    long: Option<PriceBand>,
    /// An announced change: from this Unix time `base` becomes the band.
    step: Option<(u64, PriceBand)>,
}

const fn band(input: f64, output: f64, cache_read: f64, cache_write: f64) -> PriceBand {
    PriceBand { input, output, cache_read, cache_write }
}

const fn flat(base: PriceBand) -> ModelPrice {
    ModelPrice { base, long_from: 0, long: None, step: None }
}

/// 2027-01-01T00:00:00Z, when Gemini 3.8 Flash leaves its introductory price.
const GEMINI_FLASH_STEP: u64 = 1_798_761_600;

fn model_price(provider: &str, model: &str) -> ModelPrice {
    let gpt_long = |b: PriceBand| ModelPrice {
        base: b,
        long_from: 272_000,
        long: Some(band(b.input * 2.0, b.output * 1.5, b.cache_read * 2.0, b.cache_write * 2.0)),
        step: None,
    };
    let grok = |b: PriceBand, long: PriceBand| ModelPrice { base: b, long_from: 200_000, long: Some(long), step: None };
    match (provider, model) {
        ("gemini", m) if m.contains("flash-lite") => flat(band(0.30, 2.50, 0.03, 0.0)),
        ("gemini", m) if m.contains("pro") => ModelPrice {
            base: band(2.0, 12.0, 0.2, 0.0),
            long_from: 200_000,
            long: Some(band(4.0, 18.0, 0.4, 0.0)),
            step: None,
        },
        ("gemini", m) if m.starts_with("gemini-4") => flat(band(4.0, 20.0, 0.2, 0.0)),
        ("gemini", _) => ModelPrice {
            base: band(0.75, 3.75, 0.075, 0.0),
            long_from: 0,
            long: None,
            step: Some((GEMINI_FLASH_STEP, band(1.5, 7.5, 0.15, 0.0))),
        },
        ("openai", m) if m.contains("luna") => gpt_long(band(0.10, 0.50, 0.01, 0.125)),
        ("openai", m) if m.contains("6.2-astra") => flat(band(8.0, 40.0, 0.4, 10.0)),
        ("openai", m) if m.contains("astra") => gpt_long(band(10.0, 50.0, 1.0, 12.5)),
        ("openai", m) if m.contains("terra") => flat(band(1.0, 5.0, 0.05, 1.25)),
        ("openai", "gpt-6-sol") => gpt_long(band(2.0, 10.0, 0.2, 2.5)),
        ("openai", m) if m.contains("6.2-sol") => flat(band(2.0, 10.0, 0.1, 2.5)),
        ("openai", _) => gpt_long(band(2.0, 10.0, 0.1, 2.5)),
        ("anthropic", m) if m.contains("haiku-4") => flat(band(1.0, 5.0, 0.1, 1.25)),
        ("anthropic", m) if m.contains("haiku") => ModelPrice {
            base: band(0.10, 0.50, 0.01, 0.125),
            long_from: 100_000,
            long: Some(band(0.50, 2.50, 0.05, 0.625)),
            step: None,
        },
        ("anthropic", m) if m.contains("fable") => flat(band(8.0, 40.0, 0.2, 10.0)),
        ("anthropic", m) if m.contains("opus-5-5") => flat(band(4.0, 20.0, 0.2, 5.0)),
        ("anthropic", m) if m.contains("opus") => flat(band(5.0, 25.0, 0.5, 6.25)),
        ("anthropic", m) if m.contains("sonnet-5-5") => flat(band(2.0, 10.0, 0.1, 2.5)),
        ("anthropic", _) => flat(band(2.0, 10.0, 0.2, 2.5)),
        ("xai", m) if m.contains("4.3") => grok(band(1.25, 2.50, 0.2, 0.0), band(2.5, 5.0, 0.4, 0.0)),
        ("xai", m) if m.contains("4.5") => grok(band(2.0, 6.0, 0.3, 0.0), band(4.0, 12.0, 1.0, 0.0)),
        ("xai", _) => grok(band(2.0, 6.0, 0.5, 0.0), band(4.0, 12.0, 1.0, 0.0)),
        _ => flat(band(1.0, 5.0, 0.1, 1.25)),
    }
}

/// Tokens of one model step, as the provider bills them. `input` counts every prompt token,
/// cache reads and writes included; `output` counts thinking too.
#[derive(Clone, Copy, Debug, Default)]
struct StepTokens {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
}

/// The tokens of one turn's model steps, summed on the turn's thread. The `work` row keeps them, so cache use can be read
/// per turn: `cache_read` against `input`.
#[derive(Clone, Copy, Debug, Default)]
struct TurnUsage {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    steps: u32,
}

thread_local! {
    static TURN_USAGE: std::cell::Cell<TurnUsage> = std::cell::Cell::new(TurnUsage::default());
}

fn usage_reset() {
    TURN_USAGE.with(|u| u.set(TurnUsage::default()));
}

fn usage_add(t: StepTokens) {
    TURN_USAGE.with(|u| {
        let mut v = u.get();
        v.input += t.input;
        v.cache_read += t.cache_read;
        v.cache_write += t.cache_write;
        v.output += t.output;
        v.steps += 1;
        u.set(v);
    });
}

fn usage_take() -> TurnUsage {
    TURN_USAGE.with(|u| u.replace(TurnUsage::default()))
}

/// USD of one model step at list prices, at Unix time `now`.
fn step_cost_usd(provider: &str, model: &str, t: StepTokens, now: u64) -> f64 {
    let price = model_price(provider, model);
    let base = match price.step {
        Some((from, b)) if now >= from => b,
        _ => price.base,
    };
    let rates = match price.long {
        Some(long) if price.long_from > 0 && t.input >= price.long_from => long,
        _ => base,
    };
    let uncached = t.input.saturating_sub(t.cache_read).saturating_sub(t.cache_write);
    (uncached as f64 * rates.input
        + t.cache_read as f64 * rates.cache_read
        + t.cache_write as f64 * rates.cache_write
        + t.output as f64 * rates.output)
        / 1_000_000.0
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod price_tests {
    use super::*;

    #[test]
    fn cached_input_is_billed_at_the_cache_read_rate() {
        // 100k prompt, 80k from the cache, 1k out, on Gemini 3.8 Flash in December 2026.
        let t = StepTokens { input: 100_000, cache_read: 80_000, cache_write: 0, output: 1_000 };
        let usd = step_cost_usd("gemini", "gemini-3.8-flash", t, GEMINI_FLASH_STEP - 1);
        assert!((usd - 0.02475).abs() < 1e-9, "{usd}");
        let later = step_cost_usd("gemini", "gemini-3.8-flash", t, GEMINI_FLASH_STEP);
        assert!((later - 0.0495).abs() < 1e-9, "{later}");
    }

    #[test]
    fn anthropic_cache_writes_and_long_prompts_have_their_own_rates() {
        let t = StepTokens { input: 10_000, cache_read: 0, cache_write: 10_000, output: 0 };
        assert!((step_cost_usd("anthropic", "claude-opus-5-5", t, 0) - 0.05).abs() < 1e-9);
        let long = StepTokens { input: 100_000, cache_read: 0, cache_write: 0, output: 0 };
        assert!((step_cost_usd("anthropic", "claude-haiku-5-5", long, 0) - 0.05).abs() < 1e-9);
    }
}
