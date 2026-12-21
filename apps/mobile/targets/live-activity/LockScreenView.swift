import ActivityKit
import SwiftUI
import WidgetKit

/// The activity on the Lock Screen, in Notification Center, and as a banner on an iPhone without a Dynamic Island.
struct LockScreenView: View {
  let context: ActivityViewContext<OpenSecondActivityAttributes>
  @Environment(\.colorScheme) private var scheme

  private var state: OpenSecondActivityAttributes.ContentState { context.state }
  private var ink: Ink { Ink.of(scheme) }

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack(spacing: 7) {
        EclipseMark(phase: state.phase, ink: ink, width: 20)
        Text(context.attributes.place)
          .font(.system(size: 13, weight: .medium))
          .foregroundStyle(ink.secondary)
          .lineLimit(1)
        Spacer(minLength: 8)
        StatusPill(text: state.statusLine, phase: state.phase, ink: ink)
          .layoutPriority(1)
      }
      Text(state.title)
        .font(.system(size: 17, weight: .semibold))
        .foregroundStyle(ink.primary)
        .lineLimit(1)
        .padding(.top, 9)
      if let step = state.stepTitle {
        Text(step)
          .font(.system(size: 14, weight: state.phase.isYours ? .medium : .regular))
          .foregroundStyle(state.phase.isYours ? state.phase.tint(ink) : ink.secondary)
          .lineLimit(state.phase.isYours ? 2 : 1)
          .padding(.top, 2)
      }
      if let steps = state.steps {
        StepBar(done: steps.done, total: steps.total, phase: state.phase, ink: ink)
          .padding(.top, 12)
      }
    }
    .padding(16)
    // No news for a while: it steps back rather than claim the work goes on.
    .opacity(context.isStale && state.phase == .working ? 0.6 : 1)
    .activityBackgroundTint(ink.surface.opacity(0.92))
    .activitySystemActionForegroundColor(ink.primary)
    .widgetURL(context.attributes.url)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("\(context.attributes.place), \(state.spoken)")
  }
}
