//! Tells the code if it is built for the ESP32-S3, which has vector instructions. Rust has no `cfg` of its own that tells this chip
//! from the others of the family

fn main() {
    // Gives the S3 the plain loops, to compare the results and the speed of both on the chip
    const PLAIN_LOOPS: &str = "FEAGI_ESP_32_S3_PLAIN_LOOPS";

    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed={PLAIN_LOOPS}");
    println!("cargo::rustc-check-cfg=cfg(esp_32_s3_vector_instructions)");
    let is_esp_32_s3 = std::env::var("TARGET").is_ok_and(|target| target.starts_with("xtensa-esp32s3-"));
    if is_esp_32_s3 && std::env::var_os(PLAIN_LOOPS).is_none() {
        println!("cargo::rustc-cfg=esp_32_s3_vector_instructions");
    }
}
