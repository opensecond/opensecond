import SwiftUI
import WidgetKit

/// The Dynamic Island's views. It is always black, so they are always drawn in `Ink.island`.
private let ink = Ink.island

typealias ActivityState = OpenSecondActivityAttributes.ContentState

struct CompactLeading: View {
  let state: ActivityState

  var body: some View {
    EclipseMark(phase: state.phase, ink: ink, width: 24)
      .padding(.leading, 3)
      .accessibilityHidden(false)
      .accessibilityLabel(state.spoken)
  }
}

struct CompactTrailing: View {
  let state: ActivityState

  var body: some View {
    HStack(spacing: 5) {
      switch state.phase {
      case .working:
        if let steps = state.steps {
          word("\(steps.done)/\(steps.total)")
        }
        StepRing(progress: state.progress, phase: .working, ink: ink, width: 3)
          .frame(width: 17, height: 17)
      case .waiting, .blocked:
        // The narrower the island gets (the status bar's own signs beside it), the less of it: the word goes last but one.
        ViewThatFits(in: .horizontal) {
          HStack(spacing: 5) {
            dot
            word(state.phase.short)
          }
          word(state.phase.short)
          dot
        }
      case .done:
        Image(systemName: "checkmark").font(.system(size: 11, weight: .bold))
        word(state.phase.short)
      }
    }
    .foregroundStyle(state.phase == .working ? ink.primary : state.phase.tint(ink))
    .padding(.trailing, 3)
  }

  private var dot: some View {
    Circle().fill(state.phase.tint(ink)).frame(width: 6, height: 6)
  }

  private func word(_ text: String) -> some View {
    Text(text)
      .font(.system(size: 13, weight: .semibold))
      .monospacedDigit()
      .contentTransition(.numericText())
      .lineLimit(1)
      .minimumScaleFactor(0.8)
  }
}

/// Two apps share the island: only the mark in its ring is left.
struct Minimal: View {
  let state: ActivityState

  var body: some View {
    ZStack {
      StepRing(progress: progress, phase: state.phase, ink: ink, width: 2.5)
      EclipseMark(phase: state.phase, ink: ink, width: 14)
    }
    .frame(width: 26, height: 26)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(state.spoken)
  }

  /// Your turn, or done: the ring is whole.
  private var progress: Double? {
    state.phase == .working ? state.progress : 1
  }
}

struct ExpandedLeading: View {
  let attributes: OpenSecondActivityAttributes
  let state: ActivityState

  var body: some View {
    HStack(spacing: 8) {
      EclipseMark(phase: state.phase, ink: ink, width: 26)
      VStack(alignment: .leading, spacing: 0) {
        Text(attributes.channelTitle)
          .font(.system(size: 13, weight: .semibold))
          .foregroundStyle(ink.primary)
        if attributes.agentName != attributes.channelTitle {
          Text(attributes.agentName)
            .font(.system(size: 12))
            .foregroundStyle(ink.secondary)
        }
      }
      .lineLimit(1)
    }
    .frame(height: 34)
    .padding(.leading, 4)
  }
}

struct ExpandedTrailing: View {
  let state: ActivityState

  var body: some View {
    StatusPill(text: text, phase: state.phase, ink: ink)
      .frame(height: 34)
      .padding(.trailing, 4)
  }

  private var text: String {
    if state.phase == .working, let steps = state.steps { return "\(steps.done) of \(steps.total)" }
    return state.phase.label
  }
}

/// Under the camera: the title and the step it is on, or, on your turn, what it asks first and the task it is for.
struct ExpandedBottom: View {
  let attributes: OpenSecondActivityAttributes
  let state: ActivityState

  var body: some View {
    Group {
      if state.phase.isYours {
        HStack(alignment: .center, spacing: 12) {
          lines(state.stepTitle ?? state.title, under: state.stepTitle == nil ? nil : state.title)
          Spacer(minLength: 0)
          if let url = attributes.url {
            Link(destination: url) {
              Text("Open")
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(Color(hex: 0x1A1206))
                .padding(.horizontal, 16)
                .frame(height: 34)
                .background(Capsule().fill(state.phase.tint(ink)))
            }
          }
        }
      } else {
        VStack(alignment: .leading, spacing: 0) {
          lines(state.title, under: state.stepTitle)
          if let steps = state.steps {
            StepBar(done: steps.done, total: steps.total, phase: state.phase, ink: ink)
              .padding(.top, 11)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
    }
    .padding(.horizontal, 4)
    .padding(.top, 8)
    .padding(.bottom, 4)
  }

  private func lines(_ headline: String, under line: String?) -> some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(headline)
        .font(.system(size: 16, weight: .semibold))
        .foregroundStyle(ink.primary)
      if let line {
        Text(line)
          .font(.system(size: 14))
          .foregroundStyle(ink.secondary)
      }
    }
    .lineLimit(1)
  }
}
