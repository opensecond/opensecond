import { useId } from "react";
import { StyleSheet, View } from "react-native";
import Svg, { Circle, ClipPath, Defs, Ellipse, G, LinearGradient, Path, Stop } from "react-native-svg";
import { useTheme } from "@/theme";

export interface OwnerAvatarProps {
  /** Outer diameter in points (26 in the bottom bar, 92 on the You page). */
  size?: number;
  /** When set, draws an outer ring matching active/inactive tab selection. */
  active?: boolean;
  testID?: string;
}

function sanitizeId(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9_-]/g, "") || "owner";
}

/**
 * Circular vector avatar representing the owner in the bottom bar and on the You screen.
 */
export function OwnerAvatar({ size = 26, active, testID }: OwnerAvatarProps) {
  const { colors, warm } = useTheme();
  const uid = sanitizeId(useId());
  const gradId = `${uid}-bg`;
  const clipId = `${uid}-clip`;
  const ringStyle =
    active === undefined
      ? undefined
      : {
          borderWidth: active ? 1.75 : 1,
          borderColor: active ? colors.text : warm.ringUpNext,
        };
  const innerSize = active === undefined ? size : size - (active ? 3.5 : 2);

  return (
    <View
      testID={testID}
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.wrap,
        {
          width: size,
          height: size,
          borderRadius: size / 2,
        },
        ringStyle,
      ]}
    >
      <Svg width={innerSize} height={innerSize} viewBox="0 0 64 64">
        <Defs>
          <LinearGradient id={gradId} x1="0" y1="0" x2="1" y2="1">
            <Stop offset="0" stopColor="#6CC5B4" />
            <Stop offset="1" stopColor="#2E8478" />
          </LinearGradient>
          <ClipPath id={clipId}>
            <Circle cx="32" cy="32" r="32" />
          </ClipPath>
        </Defs>
        <G clipPath={`url(#${clipId})`}>
          <Path d="M0 0h64v64H0Z" fill={`url(#${gradId})`} />
          <Path d="M9 66C9 53 19 48.5 32 48.5S55 53 55 66Z" fill="#F6E7C9" />
          <Path d="M26 42h12v8.5a6 6 0 0 1-12 0Z" fill="#D9986F" />
          <Circle cx="32" cy="31" r="15.5" fill="#EDB78F" />
          <Path d="M15.5 32C13 17 22 10.5 33 11c11 .4 17.5 8.5 15.3 21-1.6-6-4.6-9-9.3-9.9C31 25 21 22.5 15.5 32Z" fill="#3B2A20" />
          <Ellipse cx="26.5" cy="32.5" rx="2.3" ry="2.9" fill="#241D16" />
          <Ellipse cx="37.5" cy="32.5" rx="2.3" ry="2.9" fill="#241D16" />
          <Circle cx="25.7" cy="31.3" r="0.85" fill="#FFFFFF" />
          <Circle cx="36.7" cy="31.3" r="0.85" fill="#FFFFFF" />
          <Path d="M28 38.7q4 3 8 0" fill="none" stroke="#241D16" strokeWidth="1.6" strokeLinecap="round" />
        </G>
      </Svg>
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: {
    alignItems: "center",
    justifyContent: "center",
    overflow: "hidden",
  },
});
