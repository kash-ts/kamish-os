use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::process::ExitCode;

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn print_usage() {
    eprintln!(
        "Usage:\n\
         \x20 kamish-plugin-sign keygen <out_prefix>\n\
         \x20 kamish-plugin-sign sign <secret_key_hex_file> <plugin_file>\n\
         \x20 kamish-plugin-sign verify <public_key_hex> <plugin_file> <signature_hex>"
    );
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        return ExitCode::FAILURE;
    }

    match args[1].as_str() {
        "keygen" => {
            if args.len() != 3 {
                print_usage();
                return ExitCode::FAILURE;
            }
            let prefix = &args[2];
            let signing = SigningKey::generate(&mut OsRng);
            let verifying = signing.verifying_key();
            let secret_hex = hex::encode(signing.to_bytes());
            let public_hex = hex::encode(verifying.to_bytes());
            if let Err(e) = fs::write(format!("{prefix}.key"), format!("{secret_hex}\n")) {
                eprintln!("Failed to write secret key: {e}");
                return ExitCode::FAILURE;
            }
            if let Err(e) = fs::write(format!("{prefix}.pub"), format!("{public_hex}\n")) {
                eprintln!("Failed to write public key: {e}");
                return ExitCode::FAILURE;
            }
            println!(
                "{}",
                json!({
                    "secret_key_file": format!("{prefix}.key"),
                    "public_key_file": format!("{prefix}.pub"),
                    "public_key": public_hex,
                })
            );
            ExitCode::SUCCESS
        }
        "sign" => {
            if args.len() != 4 {
                print_usage();
                return ExitCode::FAILURE;
            }
            let secret_raw = match fs::read_to_string(&args[2]) {
                Ok(s) => s.trim().to_string(),
                Err(e) => {
                    eprintln!("Failed to read secret key: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let secret_bytes = match hex::decode(&secret_raw) {
                Ok(b) if b.len() == 32 => b,
                _ => {
                    eprintln!("Secret key must be 32 bytes hex");
                    return ExitCode::FAILURE;
                }
            };
            let payload = match fs::read(&args[3]) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("Failed to read plugin file: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let arr: [u8; 32] = secret_bytes.try_into().expect("checked length");
            let signing = SigningKey::from_bytes(&arr);
            let sig = signing.sign(&payload);
            let public_hex = hex::encode(signing.verifying_key().to_bytes());
            let sig_hex = hex::encode(sig.to_bytes());
            println!(
                "{}",
                json!({
                    "sha256": sha256_hex(&payload),
                    "signature": sig_hex,
                    "public_key": public_hex,
                })
            );
            ExitCode::SUCCESS
        }
        "verify" => {
            if args.len() != 5 {
                print_usage();
                return ExitCode::FAILURE;
            }
            let pk_bytes = match hex::decode(args[2].trim()) {
                Ok(b) if b.len() == 32 => b,
                _ => {
                    eprintln!("Public key must be 32 bytes hex");
                    return ExitCode::FAILURE;
                }
            };
            let payload = match fs::read(&args[3]) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("Failed to read plugin file: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let sig_bytes = match hex::decode(args[4].trim()) {
                Ok(b) if b.len() == 64 => b,
                _ => {
                    eprintln!("Signature must be 64 bytes hex");
                    return ExitCode::FAILURE;
                }
            };
            let pk_arr: [u8; 32] = pk_bytes.try_into().expect("checked length");
            let sig_arr: [u8; 64] = sig_bytes.try_into().expect("checked length");
            let Ok(vk) = VerifyingKey::from_bytes(&pk_arr) else {
                eprintln!("Invalid Ed25519 public key");
                return ExitCode::FAILURE;
            };
            let sig = Signature::from_bytes(&sig_arr);
            match vk.verify(&payload, &sig) {
                Ok(()) => {
                    println!("OK");
                    ExitCode::SUCCESS
                }
                Err(_) => {
                    eprintln!("INVALID SIGNATURE");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            print_usage();
            ExitCode::FAILURE
        }
    }
}
