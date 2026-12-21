import SwiftUI

/// Where the work is: the content state's `status`, read. A word this build doesn't know is work going on.
enum Phase {
  case working, waiting, done, blocked

  init(_ status: String) {
    switch status {
    case "waiting": self = .waiting
    case "done": self = .done
    case "blocked": self = .blocked
    default: self = .working
    }
  }

  /// It is your turn: the mark is half lit.
  var isYours: Bool { self == .waiting || self == .blocked }

  func tint(_ ink: Ink) -> Color {
    switch self {
    case .working: return ink.accent
    case .waiting: return ink.amber
    case .blocked: return ink.blocked
    case .done: return ink.primary
    }
  }

  /// The tint for small letters.
  func text(_ ink: Ink) -> Color {
    self == .working ? ink.accentText : tint(ink)
  }

  /// In a word or two, where there is room for no more.
  var short: String {
    switch self {
    case .working: return "Working"
    case .waiting: return "Needs you"
    case .done: return "Done"
    case .blocked: return "Blocked"
    }
  }

  var label: String {
    switch self {
    case .working: return "Working"
    case .waiting: return "Waiting on you"
    case .done: return "Completed"
    case .blocked: return "Blocked"
    }
  }
}

extension OpenSecondActivityAttributes {
  var url: URL? { URL(string: deepLinkUrl) }

  /// Who works where: `Northstar · Scout`, or only the room when they have the same name.
  var place: String {
    agentName.isEmpty || agentName == channelTitle ? channelTitle : "\(channelTitle) · \(agentName)"
  }
}

extension OpenSecondActivityAttributes.ContentState {
  var phase: Phase { Phase(status) }

  /// Its steps, done and in all; nil without a plan.
  var steps: (done: Int, total: Int)? {
    guard let total = stepsTotal, total > 0 else { return nil }
    return (min(max(stepsDone ?? 0, 0), total), total)
  }

  /// How far it is, from 0 to 1; nil without a plan.
  var progress: Double? {
    steps.map { Double($0.done) / Double($0.total) }
  }

  /// `Working · 3 of 7`, `Waiting on you`.
  var statusLine: String {
    guard phase == .working, let steps else { return phase.label }
    return "\(phase.label) · \(steps.done) of \(steps.total)"
  }

  /// What VoiceOver reads for the whole activity.
  var spoken: String {
    [title, statusLine, stepTitle].compactMap { $0 }.joined(separator: ", ")
  }
}
