// SPDX-FileCopyrightText: 2026 Sigmastone OÜ
// SPDX-License-Identifier: MIT-0

//! The example algorithm: long while the price is above its own moving average, flat below it.
//!
//! Deliberately a simple rule, because the point of this file is the *shape* rather than the
//! strategy. Between them, the methods below use every hook an algorithm has: a parameter object
//! with a schema and a range for each number, a declared instrument slot its ticker is assigned to,
//! a declared indicator resolved to a handle, the rules of its instrument, an order sized by them, and
//! a piece of state that has to survive a pause.
//!
//! # Two kinds of number
//!
//! A price, a quantity and a balance are a [`Decimal`]: the number as the venue wrote it, which an
//! order must carry exactly. An indicator is an `f64`, because it is a statistic and nothing is
//! settled in it. The rule decides in `f64` (is the close above the average?) and the order is sized
//! in decimals (how much does this cash buy at this price?). A candle gives its close both ways for
//! that reason: [`OHLC::close`] and [`OHLC::close_f64`].

use std::collections::{HashMap, HashSet};

use neurotrader_sdk::prelude::*;
// Through the SDK rather than as a dependency of this crate, so that events reach the engine's
// subscriber instead of a second, unconfigured one. `targets::ALGORITHM` is the only target an
// algorithm may log under; the engine builds its filter from a fixed list and drops anything else.
use neurotrader_sdk::tracing;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The name this algorithm gives its moving average.
///
/// One constant because it is three things at once: the handle it reads the value by, the column the
/// run's indicator file carries, and what a chart will label the line. They must agree, so they are
/// written once.
const TREND: &str = "trend";

/// The key of the one instrument this algorithm takes.
const TRADED: &str = "traded";

/// Headroom left off a buy.
///
/// An order is sized from the close of the candle it is decided on and fills at the *open* of the
/// next one. A buy sized to the last cent is rejected outright if the market gapped up in between,
/// rather than trimmed to fit, so a little is left behind on purpose.
///
/// A hundredth, which leaves 0.99 of the cash for the order. Written as an integer and a scale, so
/// that it is exactly 0.99 and not the nearest `f64` to it.
fn committed() -> Decimal {
    Decimal::new(99, 2)
}

/// The decimal places a quantity is held to on an instrument whose venue published no step.
///
/// The engine keeps an amount to eight places and floors an order to them, so a quantity floored
/// here is the quantity the broker records.
const PLACES: u32 = 8;

/// What the engine will let an operator set.
///
/// `#[serde(default)]` on the struct is what makes every field optional in the request: an instance
/// created with no parameters at all gets [`Default`], and one that sets a single field gets the
/// defaults for the rest.
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(default)]
pub struct Parameters {
    /// Window of the moving average, in candles.
    pub period: usize,
}

impl Default for Parameters {
    fn default() -> Self {
        Self { period: 20 }
    }
}

/// Everything this instance knows that it could not work out again from what it is handed.
///
/// Which side of the average the price was on last candle, and nothing else. The average itself is
/// the indicator set's and is saved and restored by the machinery that built it; the holdings and the
/// open orders come from the broker on a resume. What is left is this one flag, and it matters:
/// without it a resumed run would see its first candle as a fresh crossing and trade on it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
struct State {
    /// `None` until the average has finished warming up. There is no relationship to compare against
    /// yet, and the first candle that has one must not be read as a crossing.
    above: Option<bool>,
}

/// A single moving-average trend follower.
#[derive(Clone)]
pub struct TrendAlgorithm {
    parameters: Parameters,
    /// The declaration, rendered from `parameters` once at construction. Handed to the trait, which
    /// builds `indicators` from it during `initialize`.
    declaration: String,
    indicators: IndicatorSet,
    trend: Option<Handle>,
    /// The pair this instance trades and the two assets it moves. Resolved by `setup`.
    pair: Option<(TickerId, AssetId, AssetId)>,
    /// What the venue allows in an order, per ticker. Supplied through `rules` before `setup`.
    rules: HashMap<TickerId, InstrumentRules>,
    state: State,
    definition: Definition,
}

impl TrendAlgorithm {
    /// How the engine constructs an instance. The signature is fixed: `export_algorithms!` calls
    /// this with whatever parameters the runner was configured with, or `None`.
    ///
    /// Note what it does *not* do — no validation, and nothing that can fail. Parameters that make no
    /// sense are refused in [`validate`](Adapter::validate), where the engine can report them, and
    /// bad JSON falls back to the defaults rather than sinking the whole instance.
    pub fn new(parameters: Option<Value>) -> Self {
        let parameters: Parameters = serde_json::from_value(parameters.unwrap_or(json!({}))).unwrap_or_default();
        Self {
            parameters,
            declaration: declaration(parameters).to_string(),
            indicators: IndicatorSet::default(),
            trend: None,
            pair: None,
            rules: HashMap::new(),
            state: State::default(),
            definition: Self::definition(),
        }
    }

    /// The catalog entry. Also fixed by `export_algorithms!`, which calls it to build the manifest.
    pub fn definition() -> Definition {
        Definition {
            id: Self::id(),
            name: "Trend".to_owned(),
            description: "Buys when the price crosses above its moving average, and sells when it crosses back below.".to_owned(),
            category: HashSet::from([Category::TechnicalAnalysis]),
            parameter_schema: Some(json!({
                "type": "object",
                "properties": {
                    "period": {
                        "type": "integer",
                        "title": "Period",
                        "description": "Window of the moving average, in candles",
                        "default": 20,
                        "minimum": 2,
                        "maximum": 200,
                        "ui:widget": "spinbox",
                        "ui:step": 1
                    }
                },
                "required": ["period"]
            })),
            indicators: Some(declaration(Parameters::default())),
            slots: Some(slots()),
            host_indicators: false,
        }
    }

    /// **Choose your own, once, and never change it.**
    ///
    /// The id is the durable name for this algorithm everywhere it appears: a runner's saved
    /// configuration, a finished run's `info.json`, the API. It is the author's to pick precisely so
    /// that a runner built on one machine still resolves on another — an engine-minted id would be
    /// per-installation, and a stored run would be readable only where it was produced.
    ///
    /// Generate a fresh UUID for a new algorithm. Reusing this one means the engine cannot tell the
    /// two apart, and registering a library whose id is already registered is refused.
    pub fn id() -> AlgorithmId {
        "9c1f0a52-4d3b-4e77-9a10-2f6b8c5d1e40".into()
    }
}

/// The instruments this algorithm takes: one, which it reads and trades, and of which it requires
/// nothing. A requirement goes on either side: `.base(Requirement::class(AssetType::Crypto))` for any
/// crypto asset, `.quote(Requirement::asset(id, "EUR", "Euro"))` for an instrument priced in the euro.
///
/// Declared rather than counted in `validate`, so that the engine's catalog of algorithms says what
/// this one takes, and so that a set of tickers is refused in the same words by every algorithm.
fn slots() -> Slots {
    Slots::new(vec![Slot::new(TRADED, Role::Traded)])
}

/// The indicator declaration for one set of parameters.
///
/// A JSON document rather than a Rust value, because the boundary this crosses is meant to carry
/// algorithms that are not written in Rust. Built from the parameters rather than written out
/// literally, since the period comes from the instance —
/// [`Definition::indicators`] is this same function applied to the defaults, which is what the
/// catalog shows before anyone has configured anything.
fn declaration(parameters: Parameters) -> Value {
    json!({
        "version": CURRENT_VERSION,
        "indicators": [
            {
                "name": TREND,
                "kind": "sma",
                "params": { "period": parameters.period },
                "source": "first",
                "label": format!("SMA {}", parameters.period)
            }
        ]
    })
}

/// The quantity one order buys with `cash` at `price`, or `None` where that is nothing the venue
/// takes.
///
/// Where the venue published a step, [`InstrumentRules::affordable`] answers: the largest multiple of
/// the step the cash pays for, or nothing when that is under the venue's minimums. An instrument
/// without a step is floored to the places the engine holds an amount to.
///
/// A quantity is always floored and never rounded to nearest, so that an order never costs more than
/// the cash it was sized from.
fn purchase(rules: &InstrumentRules, cash: Decimal, price: Decimal) -> Option<Decimal> {
    let budget = cash.checked_mul(committed())?;
    if rules.quantity_step.is_some() {
        return rules.affordable(budget, price).ok().flatten();
    }
    let quantity = budget.checked_div(price)?.round_to(PLACES, Rounding::Down);
    quantity.is_positive().then_some(quantity)
}

/// The quantity one order sells of `held` at `price`, or `None` where what is held is nothing, or
/// dust the venue will not take.
///
/// This is "sell everything". [`InstrumentRules::sellable`] floors the balance to the step, and what
/// is left under one step stays in the account. An instrument without a step sells the balance as it
/// is.
fn sale(rules: &InstrumentRules, held: Decimal, price: Decimal) -> Option<Decimal> {
    if rules.quantity_step.is_some() {
        return rules.sellable(held, price).ok().flatten();
    }
    held.is_positive().then_some(held)
}

impl Adapter for TrendAlgorithm {
    fn definition(&self) -> &Definition {
        &self.definition
    }

    fn parameters(&self) -> Option<Value> {
        serde_json::to_value(self.parameters).ok()
    }

    /// The declaration, as a string. Nothing here computes an average: this asks for one.
    fn indicators(&self) -> Option<&str> {
        Some(&self.declaration)
    }

    /// Where the built indicators live. Required of any algorithm that declares some — the trait has
    /// the machinery but, having no fields of its own, nowhere to put the result.
    fn indicator_set(&self) -> Option<&IndicatorSet> {
        Some(&self.indicators)
    }

    fn indicator_set_mut(&mut self) -> Option<&mut IndicatorSet> {
        Some(&mut self.indicators)
    }

    /// What the venue allows in an order of each instrument: the tick a price sits on, the step a
    /// quantity sits on, and the smallest order it takes.
    ///
    /// The engine supplies these before `setup`, and its broker holds every order to them, in a
    /// backtest as at the venue. Keeping them is what lets `step` send an order the broker accepts. An
    /// instrument the venue published nothing for has no entry.
    fn rules(&mut self, rules: &HashMap<TickerId, InstrumentRules>) {
        self.rules = rules.clone();
    }

    /// Refuse a configuration this strategy cannot trade, before the run starts rather than on the
    /// first candle.
    ///
    /// The period itself is not checked here: the declaration is validated against the indicator
    /// registry, which already knows what an `sma` will accept. The tickers are the slots' to judge:
    /// [`Slots::assign`] refuses a set that does not fill every slot within its requirements, in a
    /// sentence that names the algorithm, the slot and the ticker.
    fn validate(&self, tickers: Vec<Ticker>) -> Result<(), AlgorithmError> {
        slots().assign(&self.definition.name, &tickers).map(|_| ())
    }

    /// Everything to do before the first candle.
    ///
    /// The handle is looked up once, here, rather than by name on every candle — the trait has
    /// already built the set by the time this is called, which is the whole reason `initialize` is
    /// provided and this is the half an author writes.
    fn setup(&mut self, tickers: Vec<Ticker>) -> Result<(), AlgorithmError> {
        // The tickers in slot order: the one for `traded` is first, wherever it stood in what the
        // engine handed over.
        let assigned = slots().assign(&self.definition.name, &tickers)?;
        let ticker = &assigned[0];
        self.pair = Some((*ticker.id(), *ticker.base(), *ticker.quote()));
        self.trend = self.indicators.handle(TREND);
        self.state = State::default();
        Ok(())
    }

    /// One candle in, the actions it wants out.
    fn step(
        &mut self,
        holdings: &HashMap<AssetId, Holding>,
        open_orders: &[Order],
        market_state: &HashMap<TickerId, OHLC>,
        _account: &AccountView,
    ) -> Vec<Action> {
        let (Some(handle), Some((ticker, base, quote))) = (self.trend, self.pair) else {
            tracing::warn!(target: targets::ALGORITHM, "Trend: stepped before setup; skipping.");
            return vec![];
        };
        let Some(candle) = market_state.get(&ticker) else {
            return vec![];
        };

        let average = self.indicators.value(handle);
        // The close as the venue wrote it. Every quantity below is sized at this price.
        let price = candle.close();
        // Warm-up is the indicator's: it reports `NaN` until its window is full, never `0.0`, which
        // would be a plausible reading. Testing for finiteness rather than counting candles means the
        // algorithm does not have to know the period it asked for.
        if !average.is_finite() || !price.is_positive() {
            return vec![];
        }

        // The decision is a comparison of two statistics, so it reads the close as an `f64`.
        let above = candle.close_f64() > average;
        // Recorded before anything else can return early, so that a crossing is never seen twice.
        let crossed = match self.state.above.replace(above) {
            Some(previous) => previous != above,
            None => false,
        };
        if !crossed {
            return vec![];
        }

        // `open_orders` is what this instance still has working with the broker. An order already out
        // there means it is committed, and a second one sized against the same balance would be
        // rejected — an algorithm knows what it asked for, but only the broker knows what became of
        // it, which is why this is supplied rather than remembered.
        if !open_orders.is_empty() {
            tracing::debug!(target: targets::ALGORITHM, "Trend: {} crossed while an order was working; skipping.", ticker);
            return vec![];
        }

        let none = InstrumentRules::none();
        let rules = self.rules.get(&ticker).unwrap_or(&none);
        let (side, quantity) = if above {
            let cash = holdings.get(&quote).cloned().unwrap_or_default().free();
            (OrderSide::Buy, purchase(rules, cash, price))
        } else {
            // Out of the whole position. There is nothing to short, so a downward crossing with
            // nothing held is simply not a trade.
            let held = holdings.get(&base).cloned().unwrap_or_default().free();
            (OrderSide::Sell, sale(rules, held, price))
        };
        // Nothing to trade, or less than the venue takes: the crossing passes without an order.
        let Some(quantity) = quantity else {
            return vec![];
        };

        tracing::debug!(
            target: targets::ALGORITHM,
            "Trend: {:?} {} of {} at ~{} (average {:.6}).",
            side, quantity, ticker, price, average
        );
        vec![Action::SubmitOrder {
            // Left at the default: the host stamps the real instance id on everything this returned.
            initiator: AlgorithmInstanceId::default(),
            order: Order::new_market_order(ticker, side, quantity, TimeInForce::GoodTillCanceled),
        }]
    }

    /// What a paused run has to write down. Only the flag — see [`State`].
    fn store_state(&self) -> Option<Value> {
        serde_json::to_value(self.state).ok()
    }

    /// A payload this algorithm cannot read is an error rather than something to carry on from:
    /// resuming half-restored would silently make different decisions from the ones the run was
    /// making before the pause, which is worse than refusing to resume.
    fn restore_state(&mut self, state: &Value) -> Result<(), AlgorithmError> {
        self.state =
            serde_json::from_value(state.clone()).map_err(|error| AlgorithmError::InvalidParameters("Trend".to_owned(), error.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().expect("a decimal")
    }

    /// The rules of a pair like BTCEUR: a cent, a hundred-thousandth of a coin, at least five euros.
    fn rules() -> InstrumentRules {
        InstrumentRules {
            price_tick: Some(d("0.01")),
            quantity_step: Some(d("0.00001")),
            quantity_min: Some(d("0.00001")),
            notional_min: Some(d("5")),
            ..InstrumentRules::none()
        }
    }

    #[test]
    fn a_purchase_is_floored_to_the_step_and_held_to_the_minimum() {
        // 0.99 of 1000 is 990, which pays for 0.0198 at 50000 and not a step more.
        assert_eq!(purchase(&rules(), d("1000"), d("50000")), Some(d("0.0198")));
        // 0.99 of 1000 at 70000.07 is 0.014142...: floored, never rounded up.
        assert_eq!(purchase(&rules(), d("1000"), d("70000.07")), Some(d("0.01414")));
        // Three euros buy less than the venue's smallest order.
        assert_eq!(purchase(&rules(), d("3"), d("50000")), None);
    }

    #[test]
    fn a_sale_leaves_what_is_under_one_step_and_refuses_dust() {
        assert_eq!(sale(&rules(), d("0.123456789"), d("50000")), Some(d("0.12345")));
        // 0.00009 at 50000 is 4.50, under the smallest order.
        assert_eq!(sale(&rules(), d("0.00009"), d("50000")), None);
        assert_eq!(sale(&rules(), Decimal::ZERO, d("50000")), None);
    }

    #[test]
    fn an_instrument_without_rules_is_held_to_eight_places() {
        let none = InstrumentRules::none();
        assert_eq!(purchase(&none, d("1000"), d("70000.07")), Some(d("0.01414284")));
        assert_eq!(sale(&none, d("0.123456789"), d("50000")), Some(d("0.123456789")));
        assert_eq!(sale(&none, Decimal::ZERO, d("50000")), None);
    }
}
