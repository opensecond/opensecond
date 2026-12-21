import SwiftUI

/// The OpenSecond mark's geometry (assets/brand/README.md): a disc, and beside it the crescent cut from a second disc of
/// the same size. The whole is 98 by 70 units.
private enum Eclipse {
  static let size = CGSize(width: 98, height: 70)
  static let radius: CGFloat = 35
  /// The circle around the left disc's centre that cuts the crescent out of the right one.
  static let cutRadius: CGFloat = 44.82187
  /// Where that circle meets the right disc, seen from the left disc's centre: atan2(35, 28).
  static let cutAngle = Angle(degrees: 51.3402)

  /// Fits the mark in `rect`, centred.
  static func fit(_ rect: CGRect) -> CGAffineTransform {
    let scale = min(rect.width / size.width, rect.height / size.height)
    return CGAffineTransform(
      translationX: rect.midX - size.width * scale / 2,
      y: rect.midY - size.height * scale / 2
    ).scaledBy(x: scale, y: scale)
  }
}

struct EclipseDisc: Shape {
  func path(in rect: CGRect) -> Path {
    let side = Eclipse.radius * 2
    return Path(ellipseIn: CGRect(x: 0, y: 0, width: side, height: side)).applying(Eclipse.fit(rect))
  }
}

struct EclipseCrescent: Shape {
  func path(in rect: CGRect) -> Path {
    var path = Path()
    // The right disc's right half, down, then back up along the cut.
    path.addArc(
      center: CGPoint(x: 63, y: 35), radius: Eclipse.radius,
      startAngle: .degrees(-90), endAngle: .degrees(90), clockwise: false)
    path.addArc(
      center: CGPoint(x: 35, y: 35), radius: Eclipse.cutRadius,
      startAngle: Eclipse.cutAngle, endAngle: -Eclipse.cutAngle, clockwise: true)
    path.closeSubpath()
    return path.applying(Eclipse.fit(rect))
  }
}

/// The mark, `width` points wide: whole in the text's colour while OpenSecond has the work, and half lit in amber (the
/// crescent bright, the disc in its shade) while it is your turn.
struct EclipseMark: View {
  let phase: Phase
  let ink: Ink
  let width: CGFloat

  var body: some View {
    ZStack {
      EclipseDisc().fill(phase.isYours ? phase.tint(ink).opacity(0.38) : ink.primary)
      EclipseCrescent().fill(phase.isYours ? phase.tint(ink) : ink.primary)
    }
    .frame(width: width, height: width * 70 / 98)
    .accessibilityHidden(true)
  }
}
