import { memo, useMemo } from "react";
import { View } from "react-native";
import Animated, { FadeIn, useReducedMotion } from "react-native-reanimated";
import { useTheme } from "@/theme";
import { StreamingMarkdown } from "@/ui";
import { chatInk } from "./chatCard";
import { assistantSurfaceStyle, warmAssistantSurface } from "./chatSurface";
import { hasMarkdownBlockSyntax } from "./streamingLayout";
import { useTextPacer } from "./useTextPacer";
import { useWarmChat } from "./warmChat";

/**
 * Live token-streaming assistant bubble for 1:1 direct chats (multi-agent group channels stay buffered in `WorkingGroup`).
 */
export const StreamingBubble = memo(function StreamingBubble({
  text,
  turnId,
  onLink,
}: {
  text: string;
  turnId?: number | null;
  onLink: (url: string) => void;
}) {
  const theme = useTheme();
  const { spacing } = theme;
  const reduced = useReducedMotion();
  const warmLook = useWarmChat();
  const { visibleText } = useTextPacer(turnId, text);
  const rich = useMemo(() => hasMarkdownBlockSyntax(visibleText), [visibleText]);

  if (visibleText.trim() === "") return null;

  const surface = warmLook ? warmAssistantSurface(chatInk(theme), rich) : assistantSurfaceStyle(theme, rich);

  return (
    <Animated.View entering={reduced ? undefined : FadeIn.duration(160)} style={[surface.container, { marginTop: spacing.xs }]}>
      <View testID="streaming-bubble" style={[surface.surface, { gap: spacing.xs }]}>
        <StreamingMarkdown text={visibleText} split taskRefs onLink={onLink} />
      </View>
    </Animated.View>
  );
});
