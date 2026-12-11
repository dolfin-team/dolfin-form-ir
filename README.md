# dolfin-form-ir

[![crates.io](https://img.shields.io/crates/v/dolfin-form-ir.svg)](https://crates.io/crates/dolfin-form-ir)
[![docs.rs](https://docs.rs/dolfin-form-ir/badge.svg)](https://docs.rs/dolfin-form-ir)
[![license](https://img.shields.io/crates/l/dolfin-form-ir.svg)](https://github.com/dolfin-team/dolfin-form-ir)

Form IR for Dolfin: the form spec a runtime renders, as serde structs served as JSON.

With the `derive` feature it derives a form spec from SHACL shapes (through [dolfin-shacl](https://github.com/dolfin-team/dolfin-shacl)). Leave `derive` off for wasm builds.

Part of the [Dolfin language](https://www.dolfin.fr) tool suite.

## License

MIT
