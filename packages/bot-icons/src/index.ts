export {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_PATH,
  BOT_BODY_RADIUS,
  BOT_CAST,
  BOT_CAST_PRESETS,
  BOT_CAST_ROLES,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  botGradients,
  mixHex,
  type BotCastMember,
  type BotCastPresetName,
  type BotCastRole,
  type BotDesignRole,
  type BotGradientStops,
} from "./cast";
export {
  resolveBotIcon,
  resolveBotPreset,
  resolveBotRole,
  resolveHairstyleCode,
  type BotIconInput,
  type BotPresetResolution,
  type ResolvedBotIcon,
} from "./resolve";
export {
  BOT_HAIRSTYLES,
  BOT_HAIRSTYLE_CODES,
  BOT_HAIRSTYLE_LIST,
  type BotHairstyle,
  type BotHairstyleCode,
  type BotHairstyleRow,
} from "./styles";
export { renderBotIconSvg, type BotIconSvgOptions } from "./svg";
