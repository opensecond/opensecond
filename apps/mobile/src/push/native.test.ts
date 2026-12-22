import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NotificationResponse } from "expo-notifications";

const mocks = vi.hoisted(() => ({
  getInitialURL: vi.fn<() => Promise<string | null>>(async () => null),
  addUrlListener: vi.fn(() => ({ remove: vi.fn() })),
  getLastNotificationResponse: vi.fn<() => NotificationResponse | null>(() => null),
  tapListener: null as ((response: NotificationResponse) => void) | null,
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  Linking: {
    getInitialURL: mocks.getInitialURL,
    addEventListener: mocks.addUrlListener,
  },
}));

vi.mock("expo-application", () => ({ getIosPushNotificationServiceEnvironmentAsync: vi.fn(async () => "production") }));
vi.mock("expo-device", () => ({ isDevice: true }));
vi.mock("expo-notifications", () => ({
  AndroidImportance: { LOW: 2, DEFAULT: 3, HIGH: 4, MAX: 5 },
  setNotificationHandler: vi.fn(),
  getLastNotificationResponse: mocks.getLastNotificationResponse,
  addNotificationResponseReceivedListener: (listener: (response: NotificationResponse) => void) => {
    mocks.tapListener = listener;
    return { remove: vi.fn() };
  },
}));

const { createNotificationLinking } = await import("./native");

function pushResponse(payload: Record<string, unknown>): NotificationResponse {
  return {
    notification: {
      request: {
        content: { data: {} },
        trigger: { payload },
      },
    },
  } as unknown as NotificationResponse;
}

describe("createNotificationLinking", () => {
  beforeEach(() => {
    mocks.getInitialURL.mockResolvedValue(null);
    mocks.getLastNotificationResponse.mockReturnValue(null);
    mocks.tapListener = null;
  });

  it("reports cold-start notification opens with link and roomId", async () => {
    mocks.getLastNotificationResponse.mockReturnValue(pushResponse({ link: "opensecond://chat?room=7", room_id: 7 }));
    const onOpen = vi.fn();
    const linking = createNotificationLinking(onOpen);

    const url = await linking.getInitialURL!();
    expect(url).toBe("opensecond://chat?room=7");
    expect(onOpen).toHaveBeenCalledWith({ link: "opensecond://chat?room=7", roomId: 7 });
  });

  it("reports warm notification taps and derives roomId from the link when absent", () => {
    const onOpen = vi.fn();
    const listener = vi.fn();
    const linking = createNotificationLinking(onOpen);
    const cleanup = linking.subscribe!(listener);

    mocks.tapListener?.(pushResponse({ link: "opensecond://chat?room=5" }));

    expect(onOpen).toHaveBeenCalledWith({ link: "opensecond://chat?room=5", roomId: 5 });
    expect(listener).toHaveBeenCalledWith("opensecond://chat?room=5");
    cleanup?.();
  });
});
