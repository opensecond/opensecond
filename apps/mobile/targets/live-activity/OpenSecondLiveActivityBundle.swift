import ActivityKit
import SwiftUI
import WidgetKit

@main
struct OpenSecondLiveActivityBundle: WidgetBundle {
  var body: some Widget {
    OpenSecondLiveActivityWidget()
  }
}

/// What a task is doing, on the Lock Screen and in the Dynamic Island.
struct OpenSecondLiveActivityWidget: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: OpenSecondActivityAttributes.self) { context in
      LockScreenView(context: context)
    } dynamicIsland: { context in
      DynamicIsland {
        DynamicIslandExpandedRegion(.leading) {
          ExpandedLeading(attributes: context.attributes, state: context.state)
            .dynamicIsland(verticalPlacement: .belowIfTooWide)
        }
        DynamicIslandExpandedRegion(.trailing) {
          ExpandedTrailing(state: context.state)
        }
        DynamicIslandExpandedRegion(.bottom) {
          ExpandedBottom(attributes: context.attributes, state: context.state)
        }
      } compactLeading: {
        CompactLeading(state: context.state)
      } compactTrailing: {
        CompactTrailing(state: context.state)
      } minimal: {
        Minimal(state: context.state)
      }
      .keylineTint(context.state.phase.tint(Ink.island))
      .widgetURL(context.attributes.url)
    }
  }
}
