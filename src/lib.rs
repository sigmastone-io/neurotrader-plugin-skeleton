// SPDX-FileCopyrightText: 2026 Sigmastone OÜ
// SPDX-License-Identifier: MIT-0

//! A starting point for a NeuroTrader algorithm plugin.
//!
//! Copy this crate, replace the algorithm in [`trend`] with your own, and give it a fresh
//! [`AlgorithmId`](neurotrader_sdk::quant::algorithm::AlgorithmId). Everything else here is already
//! in the shape the engine expects.
//!
//! # What makes this a plugin
//!
//! Two things, and only two. The crate is a `cdylib`, so it builds to a `.dll`, `.so` or `.dylib`
//! the engine can load. And it invokes `export_algorithms!` once, below, which generates the
//! `extern "C"` symbols the engine resolves. There is no other FFI to write and none to read: an
//! algorithm is an [`Adapter`](neurotrader_sdk::quant::algorithm::Adapter) implementation and
//! nothing more.
//!
//! # One library, several algorithms
//!
//! `export_algorithms!` takes a list. A library publishing three algorithms names all three in one
//! invocation, its manifest carries all three, and the engine registers them one at a time. They are
//! addressed by id rather than by position, so the order here is not part of anything.

pub mod trend;

use trend::TrendAlgorithm;

// The whole of this crate's FFI. Add an algorithm by naming it here as well.
neurotrader_sdk::export_algorithms!(TrendAlgorithm);
