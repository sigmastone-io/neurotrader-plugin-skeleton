# Neurotrader plugin skeleton

This repository is a starting point for a trading algorithm that you write in Rust and run in
Neurotrader. Neurotrader is a desktop application that tests trading algorithms on historical
market data and runs them on a live market. An algorithm that does not come with the application
is added to it as a plugin, which is a library that Neurotrader loads. The repository holds one
complete plugin. It is a `cdylib` that implements one example algorithm and exports the symbols
that Neurotrader loads it through. The part of Neurotrader that loads and runs a plugin is called
the engine on this page.

Copy this crate, replace `src/trend.rs` with your strategy, give it a fresh id, build it, and
register the path with a running engine. The **New Algorithm** dialog of Neurotrader starts a
project from these same files, so you need this repository only when you want to start outside the
application.

## What is actually in here

| File | What it is for |
|---|---|
| `src/lib.rs` | The `export_algorithms!` invocation. This is the entire FFI. |
| `src/trend.rs` | The example algorithm, written to use every hook once, with tests of how it sizes an order. |
| `Cargo.toml` | `crate-type = ["cdylib"]`, and the reason `panic = "abort"` must not be set. |

## Building

```bash
cargo build --release
```

The artifact is `target/release/neurotrader_plugin_skeleton.{dll,so,dylib}` depending on the
platform. **A plugin is loaded into the engine's own process**, so it must be built for the same
target triple as the engine; registration checks this and refuses a mismatch.

Formatting requires nightly, because `rustfmt.toml` sets unstable options that stable silently
declines while exiting successfully:

```bash
cargo +nightly fmt
```

## Writing your own

Three things to change, in order.

**Give it an id.** `TrendAlgorithm::id()` returns a UUID you choose once and never change. It is the
durable name for the algorithm in a runner's saved configuration, in a finished run's `info.json`,
and in the API — which is why the author picks it rather than the engine. An engine-minted id would
be per-installation, and a runner built on one machine would not resolve on another. Generate a fresh
one; registering a library whose id is already registered is refused outright.

**Implement `setup` and `step`.** Not `initialize` and `run` — those are *provided*, and each does
one thing before handing over: `initialize` builds the indicators you declared, so `setup` can
already resolve its handles, and `run` feeds them the current candle, so `step` reads values that
include it. Overriding a provided one instead of implementing its required half is the way to
silently lose every indicator.

**Declare the indicators you need, and compute none of them.** `indicators()` returns a JSON
document naming what you want; the SDK builds them, feeds them, saves them across a pause and hands
you values by handle. The engine never learns what a moving average is, and neither does your `step`.
Warm-up belongs to the indicator: a value is `NaN` until its window is full, never `0.0`, which would
be a plausible reading.

### Exact amounts and the rules of an instrument

A price, a quantity and a balance are a `Decimal`: the number as the venue wrote it, with no binary
rounding. An indicator is an `f64`, because it is a statistic and nothing is settled in it. A candle
therefore gives its close both ways, and the example uses both:

```rust
// The decision compares two statistics.
let above = candle.close_f64() > average;
// The order is sized at the price the venue wrote.
let price = candle.close();
```

Keep to that split in your own strategy. Decide in `f64` if you like, and build every amount that
goes into an order from decimals. A quantity that passed through `f64` arithmetic is slightly off
the venue's grid, and the broker refuses it.

A venue also publishes what it allows in an order of each instrument: the tick a price sits on, the
step a quantity sits on, and the smallest order it takes. The engine hands these to your algorithm
through `Adapter::rules`, before `setup`, and its broker holds every order to them, in a backtest as
at the venue. The example keeps them and lets them size its orders:

```rust
fn rules(&mut self, rules: &HashMap<TickerId, InstrumentRules>) {
    self.rules = rules.clone();
}
```

| You want | You call |
|---|---|
| The most this cash buys | `rules.affordable(cash, price)` |
| The most of this balance an order can sell | `rules.sellable(balance, price)` |
| A computed level as a price on the tick | `rules.price(value, Rounding::Down)` |
| A quantity floored to the step | `rules.floor_quantity(quantity)` |

Each returns a `Result`, whose error says that the rules have no tick or no step, or that the
arithmetic overflowed. `affordable` and `sellable` answer `Ok(None)` when the result is under the
venue's minimums, which is a crossing without an order and not an error. An instrument the venue published nothing for has no
entry in the map; the example then floors a quantity to eight decimal places, which is what the
engine holds an amount to. `purchase` and `sale` in `src/trend.rs` are the two cases side by side,
and the tests at the end of that file show what each returns.

Floor a quantity, and never round it to nearest: an order rounded up can cost more than the cash it
was sized from.

### Publishing more than one algorithm

Name them all in the one invocation:

```rust
neurotrader_sdk::export_algorithms!(TrendAlgorithm, MeanReversionAlgorithm, BreakoutAlgorithm);
```

The manifest carries all of them and the engine registers them one at a time. They are addressed by
id rather than by position, so the order here is not part of anything.

## Rules the engine cannot enforce for you

These are not style advice. Each one is something the boundary genuinely cannot check, where getting
it wrong produces a failure that looks like something else.

**Never set `panic = "abort"`.** Every export catches unwinds and reports them as a status code,
because unwinding across `extern "C"` is undefined behaviour. An abort has no unwind to catch, so a
panic in your algorithm takes the entire engine down with it. Nothing in the manifest can detect the
setting.

**Draw randomness only from the seed you are given.** `Adapter::seed` is called once, before
`initialize`, with a value derived from the run's own seed — which is recorded, so a run that draws
only from it can be replayed exactly. `rand::rng()` and the clock make a run unrepeatable, and
nothing at this boundary can stop them. If you keep a generator, save its *cursor* in `store_state`:
a resumed run is handed the same seed again, not a fresh one, so re-seeding alone would replay every
draw the run had already made.

**Anything in a `static` is shared by every instance in the process.** One library is loaded once,
and two concurrent runs — or one multi-simulation — may hold several instances of your algorithm at
the same time. An instance's own state needs no synchronization, because the engine guarantees at
most one thread inside a given instance at a time. A global is yours to synchronize.

**Your plugin runs with the engine's memory and the engine's privileges.** There is no sandbox, no
timeout on `step`, and no memory limit. That is inherent to in-process native plugins.

## Logging

Log through `neurotrader_sdk::tracing`, not a direct `tracing` dependency, and only under
`targets::ALGORITHM`.

Both halves matter. A dynamic library gets its own copy of `tracing`'s global dispatcher, so linking
the crate yourself means your events reach a second, unconfigured subscriber and are never seen. And
the engine builds its filter from a fixed list of targets, so an event under any other target is
dropped even once it arrives.

## Registering it

Registration is by **path**. The engine does not copy or store the binary; it records where the
library is, reads its manifest, and loads it at every startup from that same path.

The practical consequence is that the iteration loop is **rebuild in place, then restart the
engine.** A loaded library is never unloaded — `dlclose` while an instance is alive is a crash — so
a rebuilt plugin is picked up by the next start. You do not re-register it and do not need to.

## SDK version

The file `Cargo.toml` names one release of the SDK by its tag. The skeleton names the release
0.1.0-beta.6.1.

A release of the SDK has the version of the release of Neurotrader that it is made for, so the SDK
0.1.0-beta.6 is for Neurotrader 0.1.0-beta.6. If the SDK is released again for the same Neurotrader,
for example to correct its documentation, the version gets one more number at its end. The SDK
0.1.0-beta.6.1 is such a release, and Neurotrader 0.1.0-beta.6 loads the plugins that were built with
either of the two.

Neurotrader loads a plugin only if the plugin was
built with the SDK of the same release. If the versions differ, Neurotrader refuses the plugin, and
the message names both versions. When you update Neurotrader, move your project to the release of
the SDK that is made for it. To do so, replace the tag in `Cargo.toml` with the tag of that
release, and build the plugin again. If the compiler then reports errors in your code, the
[changelog of the SDK](https://github.com/sigmastone-io/neurotrader-sdk/blob/dev/CHANGELOG.md) says
what changed.

## Related repositories and help

The skeleton is built on [neurotrader-sdk](https://github.com/sigmastone-io/neurotrader-sdk), the
Rust SDK for Neurotrader algorithms, and the README of the SDK is the reference for everything
that the example uses. For an algorithm in C++, start from
[neurotrader-plugin-skeleton-cpp](https://github.com/sigmastone-io/neurotrader-plugin-skeleton-cpp).
An algorithm in Python needs no skeleton, and
[neurotrader-sdk-python](https://github.com/sigmastone-io/neurotrader-sdk-python) shows how to
write one.

The documentation of Neurotrader is at <https://docs.neurotrader.sigmastone.io>. The tutorial
[First plugin](https://docs.neurotrader.sigmastone.io/tutorials/first-plugin/) takes you from this
skeleton to an algorithm that runs in a simulation, and
[Plugin upload](https://docs.neurotrader.sigmastone.io/guides/plugin-upload/) describes the
**Algorithms** page of the application, where a plugin is added, built and removed.

If you find a defect in the skeleton, open an issue at
<https://github.com/sigmastone-io/neurotrader-plugin-skeleton/issues>. A question about the
application itself goes to support@sigmastone.io. Do not report a security problem in an issue,
because an issue is public. [SECURITY.md](.github/SECURITY.md) describes how to report one in
private. [CONTRIBUTING.md](.github/CONTRIBUTING.md) says how to propose a change. At present we
take proposals as issues, and we do not yet merge pull requests from outside Sigmastone. These
files and the [code of conduct](.github/CODE_OF_CONDUCT.md) are in the folder `.github`, which
describes this repository and is not part of a plugin. Delete the folder in your copy.

## Licence

The skeleton is licensed under the [MIT No Attribution License](LICENSE) (MIT-0): copy it, change it,
and license the plugin you build from it however you choose, with no notice to keep. The SPDX lines
at the top of each file are there for this repository; replace them with your own. The SDK your
plugin depends on carries its own licence, the Mozilla Public License 2.0.
