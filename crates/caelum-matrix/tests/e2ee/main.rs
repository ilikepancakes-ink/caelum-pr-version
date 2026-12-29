// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The backend against a real homeserver, with a module for each part of it.
//!
//! These tests need a homeserver with open registration, so they are ignored
//! by default. Run them against one with
//! `CAELUM_TEST_HOMESERVER=http://localhost:8008 cargo test -p caelum-matrix --test e2ee -- --ignored`.
//! A plain matrix-sdk client plays the user's other device.

// matrix-sdk's nested futures exceed the default limit.
#![recursion_limit = "256"]

#[path = "../common/mod.rs"]
mod common;
mod support;

mod account;
mod files;
mod history;
mod keys;
mod managing;
mod messages;
mod notifications;
mod rooms;
mod spaces;
mod verification;
