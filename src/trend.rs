// SPDX-FileCopyrightText: 2026 Sigmastone OÜ
// SPDX-License-Identifier: MIT-0

//! The example algorithm: long while the price is above its own moving average, flat below it.
//!
//! Deliberately a simple rule, because the point of this file is the *shape* rather than the
//! strategy. Between them, the methods below use every hook an algorithm has: a parameter object
//! with a schema and a range for each number, a declared instrument slot its ticker is assigned to,
//! a declared indicator resolved to a handle, an order, and a piece of state that has to survive a
//! pause.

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
const SAFETY_MARGIN: f64 = 0.01;

const COMMITTED: f64 = 1.0 - SAFETY_MARGIN;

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
        let price = candle.close();
        // Warm-up is the indicator's: it reports `NaN` until its window is full, never `0.0`, which
        // would be a plausible reading. Testing for finiteness rather than counting candles means the
        // algorithm does not have to know the period it asked for.
        if !average.is_finite() || !price.is_finite() || price <= 0.0 {
            return vec![];
        }

        let above = price > average;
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

        let (side, quantity) = if above {
            let cash = holdings.get(&quote).cloned().unwrap_or_default().free();
            (OrderSide::Buy, cash * COMMITTED / price)
        } else {
            // Out of the whole position. There is nothing to short, so a downward crossing with
            // nothing held is simply not a trade.
            (OrderSide::Sell, holdings.get(&base).cloned().unwrap_or_default().free())
        };
        if !quantity.is_finite() || quantity <= 0.0 {
            return vec![];
        }

        tracing::debug!(
            target: targets::ALGORITHM,
            "Trend: {:?} {} of {} at ~{} (price {:.6} vs average {:.6}).",
            side, quantity, ticker, price, price, average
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
