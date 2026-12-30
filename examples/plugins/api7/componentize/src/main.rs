// SPDX-License-Identifier: MIT OR Apache-2.0
//! `componentize <module.wasm> <component.wasm>`: wraps the core module that wit-bindgen built
//! (it carries the world in a custom section) into a component. Like `wasm-tools component new`,
//! without WASI adapters: a plugin has none.

use wit_component::ComponentEncoder;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: componentize <module.wasm> <component.wasm>");
        std::process::exit(2);
    };
    let run = || -> Result<(), Box<dyn std::error::Error>> {
        let module = std::fs::read(input)?;
        let component = ComponentEncoder::default()
            .module(&module)?
            .validate(true)
            .encode()?;
        std::fs::write(output, component)?;
        Ok(())
    };
    if let Err(e) = run() {
        eprintln!("componentize: {e}");
        std::process::exit(1);
    }
}
