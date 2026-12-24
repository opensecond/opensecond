# Native crypto and compression module (modules/native-crypto): CryptoKit + zlib/optional libzstd.
Pod::Spec.new do |s|
  s.name           = 'OpenSecondNativeCrypto'
  s.version        = '0.1.0'
  s.summary        = 'Native cryptography and compression primitives for the OpenSecond app'
  s.description    = 'Accelerates X25519, Ed25519, ChaCha20-Poly1305, SHA-256, HMAC-SHA256, gzip, and optional zstd.'
  s.license        = 'PolyForm-Noncommercial-1.0.0'
  s.author         = 'OpenSecond contributors'
  s.homepage       = 'https://github.com/opensecond/opensecond'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: 'https://github.com/opensecond/opensecond.git' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks     = 'CryptoKit', 'Compression'
  s.libraries      = 'z'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.source_files   = '**/*.swift'
end
