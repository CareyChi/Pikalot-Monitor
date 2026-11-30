fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=protocol.proto");
    let descriptors = protox::compile(["protocol.proto"], ["."])?;
    prost_build::compile_fds(descriptors)?;
    Ok(())
}
