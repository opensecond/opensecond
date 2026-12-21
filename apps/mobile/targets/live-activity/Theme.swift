import SwiftUI

extension Color {
  /// A colour from its `0xRRGGBB` value.
  init(hex: UInt32) {
    self.init(
      .sRGB,
      red: Double((hex >> 16) & 0xFF) / 255,
      green: Double((hex >> 8) & 0xFF) / 255,
      blue: Double(hex & 0xFF) / 255,
      opacity: 1
    )
  }
}

/// The colours one surface is drawn with: warm obsidian in the dark (the Dynamic Island always), warm paper in the light.
struct Ink {
  let surface: Color
  let primary: Color
  let secondary: Color
  /// The part of a bar or a ring still to go.
  let track: Color
  /// Work going on.
  let accent: Color
  /// The accent in small letters: on paper it is darker, to be read on its own tint.
  let accentText: Color
  /// It waits on you: the text's colour, and the mark's.
  let amber: Color
  /// It can't go on.
  let blocked: Color

  /// The Dynamic Island: on the system's own black.
  static let island = Ink(
    surface: Color(hex: 0x0D0D0D),
    primary: Color(hex: 0xFAF9F5),
    secondary: Color(hex: 0xA8A59C),
    track: Color.white.opacity(0.16),
    accent: Color(hex: 0xD97757),
    accentText: Color(hex: 0xD97757),
    amber: Color(hex: 0xF2A64B),
    blocked: Color(hex: 0xF0785A)
  )

  static let dark = Ink(
    surface: Color(hex: 0x141413),
    primary: Color(hex: 0xFAF9F5),
    secondary: Color(hex: 0xA8A59C),
    track: Color.white.opacity(0.14),
    accent: Color(hex: 0xD97757),
    accentText: Color(hex: 0xD97757),
    amber: Color(hex: 0xF2A64B),
    blocked: Color(hex: 0xF0785A)
  )

  static let light = Ink(
    surface: Color(hex: 0xF5F3EE),
    primary: Color(hex: 0x1A1917),
    secondary: Color(hex: 0x66635B),
    track: Color.black.opacity(0.10),
    accent: Color(hex: 0xE0501E),
    accentText: Color(hex: 0xA83608),
    amber: Color(hex: 0x994500),
    blocked: Color(hex: 0xA92C09)
  )

  static func of(_ scheme: ColorScheme) -> Ink {
    scheme == .dark ? .dark : .light
  }
}
