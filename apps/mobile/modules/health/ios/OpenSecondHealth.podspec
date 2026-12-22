# The app's own Apple Health reader (modules/health): daily summaries out of HealthKit, and Health's wakes.
Pod::Spec.new do |s|
  s.name           = 'OpenSecondHealth'
  s.version        = '0.1.0'
  s.summary        = 'Daily Apple Health summaries for the OpenSecond app'
  s.description    = 'Reads daily totals (never raw samples) from HealthKit and tells the app when Health has new data.'
  s.license        = 'PolyForm-Noncommercial-1.0.0'
  s.author         = 'OpenSecond contributors'
  s.homepage       = 'https://github.com/opensecond/opensecond'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: 'https://github.com/opensecond/opensecond.git' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks     = 'HealthKit'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.source_files   = '**/*.swift'
end
