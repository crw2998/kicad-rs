//! Port of `drc_test_provider.h`: the [`DrcTestProvider`] trait and the
//! [`DrcTestProviderRegistry`] the wave-2 geometry providers plug into.
//!
//! In the C++, each provider is a `DRC_TEST_PROVIDER` subclass that
//! self-registers at static-init via `DRC_REGISTER_TEST_PROVIDER<T>` and
//! exposes `Run()`. In Rust there is no static self-registration, so a provider
//! is a module implementing [`DrcTestProvider`]; the application (or a wave-2
//! aggregator) registers an instance into a [`DrcTestProviderRegistry`], which
//! the engine iterates. Each provider receives a [`DrcTestContext`] giving it
//! access to the engine's constraint resolution and a violation sink.

use crate::drc_item::DrcItem;
use crate::engine::DrcEngine;

/// The per-run context handed to a provider: the rule engine (for
/// `eval_rules`) and a violation reporting sink.
pub struct DrcTestContext<'a> {
    pub engine: &'a DrcEngine,
    violations: &'a mut Vec<DrcItem>,
}

impl<'a> DrcTestContext<'a> {
    pub fn new(engine: &'a DrcEngine, violations: &'a mut Vec<DrcItem>) -> Self {
        DrcTestContext { engine, violations }
    }

    /// `reportViolation()`.
    pub fn report_violation(&mut self, item: DrcItem) {
        self.violations.push(item);
    }

    pub fn violations(&self) -> &[DrcItem] {
        self.violations
    }
}

/// Port of `DRC_TEST_PROVIDER`. Each check is a module implementing this.
pub trait DrcTestProvider {
    /// `GetName()`.
    fn name(&self) -> &str;

    /// `Run()`: execute the check against the board, reporting violations
    /// through `ctx`. Returns `true` on success (the C++ `bool Run()`).
    fn run(&self, ctx: &mut DrcTestContext) -> bool;
}

/// Port of `DRC_TEST_PROVIDER_REGISTRY`.
#[derive(Default)]
pub struct DrcTestProviderRegistry {
    providers: Vec<Box<dyn DrcTestProvider>>,
}

impl DrcTestProviderRegistry {
    pub fn new() -> Self {
        DrcTestProviderRegistry::default()
    }

    /// `RegisterTestProvider()`.
    pub fn register(&mut self, provider: Box<dyn DrcTestProvider>) {
        self.providers.push(provider);
    }

    /// `GetTestProviders()`.
    pub fn providers(&self) -> &[Box<dyn DrcTestProvider>] {
        &self.providers
    }

    /// Run every registered provider against `engine`, collecting violations.
    pub fn run_all(&self, engine: &DrcEngine) -> Vec<DrcItem> {
        let mut violations = Vec::new();
        for provider in &self.providers {
            let mut ctx = DrcTestContext::new(engine, &mut violations);
            provider.run(&mut ctx);
        }
        violations
    }
}
