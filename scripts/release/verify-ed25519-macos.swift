// Native macOS release-signature verification, using Apple's CryptoKit.
import CryptoKit
import Foundation

let args = CommandLine.arguments
if args.count != 4 { exit(2) }
do {
    let keyDER = try Data(contentsOf: URL(fileURLWithPath: args[1]))
    let manifest = try Data(contentsOf: URL(fileURLWithPath: args[2]))
    let signature = try Data(contentsOf: URL(fileURLWithPath: args[3]))
    let prefix = Data([0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00])
    guard keyDER.count == 44, keyDER.prefix(12) == prefix, signature.count == 64,
          !manifest.isEmpty, manifest.count <= 65536 else { exit(1) }
    let key = try Curve25519.Signing.PublicKey(rawRepresentation: keyDER.suffix(32))
    guard key.isValidSignature(signature, for: manifest) else { exit(1) }
    print("Native CryptoKit Ed25519 signature verified.")
} catch {
    fputs("Native signature verification failed.\n", stderr)
    exit(1)
}
