import { useEffect } from "react";
import { useNavigate } from "react-router";
import { listen } from "@tauri-apps/api/event";
import { useChatStore } from "../../stores/chat";
import { playSound } from "../../lib/sounds";
import { isTauri } from "../../lib/ipc";

/** Where a click on a notification popup leads (`src-tauri/src/toast.rs`). */
interface OpenTarget {
  conversation_id: string;
  message_id: string | null;
  source: string;
}

interface SoundCue {
  category: string;
  conversation_id: string;
}

const BROADCAST_SOURCES = ["department", "everyone", "selected"];

/**
 * The main window's side of the notification popup.
 *
 * A click on a card arrives here as `notify://open`: the conversation is opened at
 * the message, which is scrolled to and highlighted (the chat pane does that for
 * `focusMessageId`); a broadcast opens on the Broadcast screen. The shell has
 * already brought this window forward, so nothing new is opened.
 *
 * `notify://sound` plays the sound of a category, unless the reader is looking at
 * that very conversation.
 */
export function NotificationBridge() {
  const navigate = useNavigate();
  useEffect(() => {
    if (!isTauri()) return;
    const opened = listen<OpenTarget>("notify://open", ({ payload }) => {
      if (BROADCAST_SOURCES.includes(payload.source)) {
        void navigate("/broadcasts", { state: { focus: payload.conversation_id } });
        return;
      }
      void useChatStore.getState().open(payload.conversation_id, payload.message_id);
      void navigate("/messages/all");
    });
    const sound = listen<SoundCue>("notify://sound", ({ payload }) => {
      const reading =
        document.hasFocus() &&
        document.visibilityState === "visible" &&
        useChatStore.getState().activeId === payload.conversation_id;
      if (!reading) playSound(payload.category);
    });
    return () => {
      void opened.then((f) => f());
      void sound.then((f) => f());
    };
  }, [navigate]);
  return null;
}
