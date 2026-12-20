import type { ImageSourcePropType } from "react-native";
import { emberFaceImages, emberFaceOff } from "@/ui/emberFaces";
import { tintedFaces, type EmberFaces } from "./emberTab";

/**
 * Your ember's picture on both platforms: the ember in `tint` (ui/emberFaces.ts), and for off duty the same in grey at
 * half opacity (opensecond-face-off.png, 128 px).
 */
export const emberFacesIn = (tint: string): EmberFaces<ImageSourcePropType> => tintedFaces(tint, emberFaceImages, emberFaceOff);
