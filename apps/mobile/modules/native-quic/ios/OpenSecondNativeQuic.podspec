# Native QUIC / HTTP/3 WebTransport module (modules/native-quic): Apple Network.framework.
Pod::Spec.new do |s|
  s.name           = 'OpenSecondNativeQuic'
  s.version        = '0.1.0'
  s.summary        = 'Native QUIC/HTTP/3 WebTransport transport for the OpenSecond app'
  s.description    = 'Provides multiplexed HTTP/3 WebTransport bidirectional streams with QUIC connection migration via Network.framework.'
  s.license        = 'PolyForm-Noncommercial-1.0.0'
  s.author         = 'OpenSecond contributors'
  s.homepage       = 'https://github.com/opensecond/opensecond'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: 'https://github.com/opensecond/opensecond.git' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks     = 'Network', 'Security'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.source_files   = '**/*.swift'
end
