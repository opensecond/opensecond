#if canImport(ActivityKit)
import ActivityKit
import Foundation

/// What a live activity is about, and what it shows now.
///
/// The server's pushes name this type and carry its JSON, so its name and every property's name are part of the push
/// contract (`crates/opensecond-server/src/services/push/apns.rs`): the system decodes them with a plain `JSONDecoder`.
/// The app's bridge module, the app target and the widget extension each compile this one file; ActivityKit matches them
/// by the type's name.
@available(iOS 16.2, *)
struct OpenSecondActivityAttributes: ActivityAttributes {
  struct ContentState: Codable, Hashable {
    /// The task's or room's title.
    var title: String
    /// The step it is on, or what it asks of you.
    var stepTitle: String?
    /// `working`, `waiting`, `done` or `blocked`.
    var status: String
    var stepsDone: Int?
    var stepsTotal: Int?
    var updatedAtEpochSeconds: Int
  }

  var roomId: Int
  /// Its thread's room, when the work has a thread.
  var threadId: String?
  var taskId: Int?
  /// The room the work belongs to.
  var channelTitle: String
  /// Who does the work.
  var agentName: String
  /// What a tap opens (`opensecond://…`).
  var deepLinkUrl: String
}
#endif
