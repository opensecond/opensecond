import ExpoModulesCore

/// Live activities for the app (`modules/live-activity/index.ts`): what a task is doing, in the Dynamic Island and on
/// the Lock Screen. The work is `LiveActivityCenter`'s; without ActivityKit every call answers as if they were off.
public final class LiveActivityModule: Module {
  public func definition() -> ModuleDefinition {
    Name("OpenSecondLiveActivity")

    Events("onPushToStartToken", "onPushToken", "onDismissed")

    Function("areActivitiesEnabled") { () -> Bool in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) { return LiveActivityCenter.shared.enabled }
      #endif
      return false
    }

    Function("watch") { [weak self] in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) {
        LiveActivityCenter.shared.watch { [weak self] event, body in
          self?.sendEvent(event, body)
        }
      }
      #endif
    }

    Function("activities") { () -> [String] in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) { return LiveActivityCenter.shared.keys }
      #endif
      return []
    }

    AsyncFunction("startOrUpdateActivity") { (attributes: String, state: String) async throws -> Bool in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) {
        return try await LiveActivityCenter.shared.show(attributes: attributes, state: state)
      }
      #endif
      return false
    }

    AsyncFunction("endActivity") { (key: String, state: String?, keepSeconds: Double) async throws in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) {
        try await LiveActivityCenter.shared.end(key: key, state: state, keepSeconds: keepSeconds)
      }
      #endif
    }

    AsyncFunction("endAllActivities") { () async in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) { await LiveActivityCenter.shared.endAll() }
      #endif
    }

    AsyncFunction("pushToStartToken") { () async -> String? in
      #if canImport(ActivityKit)
      if #available(iOS 17.2, *) { return LiveActivityCenter.shared.startToken }
      #endif
      return nil
    }

    AsyncFunction("pushToken") { (key: String) async -> String? in
      #if canImport(ActivityKit)
      if #available(iOS 16.2, *) { return LiveActivityCenter.shared.token(of: key) }
      #endif
      return nil
    }
  }
}
