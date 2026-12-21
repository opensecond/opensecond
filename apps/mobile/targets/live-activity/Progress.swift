import SwiftUI

/// The plan as a bar: a segment for each step up to `mostSegments`, the one under way half lit; one bar beyond that.
struct StepBar: View {
  let done: Int
  let total: Int
  let phase: Phase
  let ink: Ink

  static let mostSegments = 12
  static let height: CGFloat = 5

  var body: some View {
    Group {
      if total <= Self.mostSegments {
        HStack(spacing: 3) {
          ForEach(0..<total, id: \.self) { step in
            Capsule().fill(colour(of: step))
          }
        }
      } else {
        GeometryReader { space in
          ZStack(alignment: .leading) {
            Capsule().fill(ink.track)
            Capsule()
              .fill(phase.tint(ink))
              .frame(width: max(Self.height, space.size.width * CGFloat(done) / CGFloat(total)))
          }
        }
      }
    }
    .frame(height: Self.height)
    .accessibilityHidden(true)
  }

  private func colour(of step: Int) -> Color {
    if step < done { return phase.tint(ink) }
    if step == done, phase != .done { return phase.tint(ink).opacity(0.42) }
    return ink.track
  }
}

/// The plan as a ring. Without a plan it is an open quarter: a live activity can't animate on its own, so nothing spins.
struct StepRing: View {
  let progress: Double?
  let phase: Phase
  let ink: Ink
  let width: CGFloat

  var body: some View {
    ZStack {
      Circle().stroke(ink.track, lineWidth: width)
      Circle()
        .trim(from: 0, to: progress.map { max($0, 0.02) } ?? 0.25)
        .stroke(phase.tint(ink), style: StrokeStyle(lineWidth: width, lineCap: .round))
        .rotationEffect(.degrees(-90))
    }
    .padding(width / 2)
    .accessibilityHidden(true)
  }
}

/// The status in a tinted capsule.
struct StatusPill: View {
  let text: String
  let phase: Phase
  let ink: Ink

  var body: some View {
    HStack(spacing: 4) {
      if phase == .done {
        Image(systemName: "checkmark").font(.system(size: 9, weight: .bold))
      }
      Text(text)
        .font(.system(size: 12, weight: .semibold))
        .monospacedDigit()
        .contentTransition(.numericText())
        .lineLimit(1)
        .minimumScaleFactor(0.8)
    }
    .foregroundStyle(phase.text(ink))
    .padding(.horizontal, 8)
    .frame(height: 22)
    .background(Capsule().fill(phase.tint(ink).opacity(0.15)))
  }
}
