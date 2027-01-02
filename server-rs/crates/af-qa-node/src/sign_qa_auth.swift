import CryptoKit
import Foundation
import Security

let request = try JSONDecoder().decode([String: [UInt8]].self, from: FileHandle.standardInput.readDataToEndOfFile())
guard let tag = request["tag"], let message = request["message"], let expected = request["publicKey"] else { exit(1) }
let query: [CFString: Any] = [
    kSecClass: kSecClassKey,
    kSecAttrKeyClass: kSecAttrKeyClassPrivate,
    kSecAttrKeyType: kSecAttrKeyTypeECSECPrimeRandom,
    kSecAttrTokenID: kSecAttrTokenIDSecureEnclave,
    kSecAttrApplicationTag: Data(tag),
    kSecUseDataProtectionKeychain: true,
    kSecReturnRef: true
]
var result: CFTypeRef?
guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess, let result else { exit(1) }
let key = result as! SecKey
guard let attributes = SecKeyCopyAttributes(key) as? [CFString: Any],
      attributes[kSecAttrTokenID] as? String == kSecAttrTokenIDSecureEnclave as String,
      let publicKey = SecKeyCopyPublicKey(key),
      let bytes = SecKeyCopyExternalRepresentation(publicKey, nil), bytes as Data == Data(expected),
      let signature = SecKeyCreateSignature(key, .ecdsaSignatureMessageX962SHA256, Data(message) as CFData, nil)
else { exit(1) }
let raw = try P256.Signing.ECDSASignature(derRepresentation: signature as Data).rawRepresentation
FileHandle.standardOutput.write(raw)
