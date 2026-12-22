# The app's live activities (modules/live-activity): starts, updates and ends them, and hands the app their push tokens.
Pod::Spec.new do |s|
  s.name           = 'OpenSecondLiveActivity'
  s.version        = '0.1.0'
  s.summary        = 'Live activities for the OpenSecond app'
  s.description    = 'Shows what a task is doing in the Dynamic Island and on the Lock Screen, and reads the tokens that update it by push.'
  s.license        = 'PolyForm-Noncommercial-1.0.0'
  s.author         = 'OpenSecond contributors'
  s.homepage       = 'https://github.com/opensecond/opensecond'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: 'https://github.com/opensecond/opensecond.git' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.weak_frameworks = 'ActivityKit'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.source_files   = '**/*.swift'
end
