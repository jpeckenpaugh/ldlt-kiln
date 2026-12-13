# Architecture

Lodolite Kiln builds, stages, runs, tests, verifies, and packages Lodolite Brix appliances.

## Separation of concerns

- **Brix** defines how an appliance operates. A released appliance must run without Kiln.
- **Kiln** produces and checks artifacts. Kiln may depend on released Brix contracts and invoke host runners. No Brix runtime crate depends on Kiln.

## Crate structure

Kiln starts as `crates/ldlt-kiln` with a thin CLI (`kiln`) over testable modules:

- `manifest` — Versioned build recipe and package manifest parsing and validation.
- `build` — Toolchain selection, locked builds, and target-specific compilation.
- `run` — Host execution orchestration.
- `replay` — Deterministic fixture replay and canonical state hashing.
- `verify` — Cross-target behavioral comparison, divergence reporting, and machine-readable JSON reports.
