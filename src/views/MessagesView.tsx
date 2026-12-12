import { useEffect } from "react";
import { Navigate, useParams } from "react-router";
import { MessagesSquare, X } from "lucide-react";
import { EmptyState } from "../components/ui";
import { Onboarding, useOrgCreated } from "../components/onboarding/Onboarding";
import { ChatPane } from "../components/chat/ChatPane";
import { ConversationList } from "../components/chat/ConversationList";
import { useChatStore } from "../stores/chat";
import { useIdentityStore } from "../stores/identity";
import { plural } from "../lib/format";
import { chatRoute } from "../lib/navigation";

export function MessagesView() {
  // Which place of the rail this path is, and what of the list it shows. A name an
  // earlier version used (`starred`, …) and an unknown one lead to a current one.
  const route = chatRoute(useParams().filter);
  const status = useIdentityStore((s) => s.status);
  const peers = useIdentityStore((s) => s.peers);
  const conversations = useChatStore((s) => s.conversations);
  const activeId = useChatStore((s) => s.activeId);
  const error = useChatStore((s) => s.error);
  const setError = useChatStore((s) => s.setError);
  const close = useChatStore((s) => s.close);
  const orgKeyNotice = useOrgCreated((s) => s.path) != null;

  // Escape leaves the open conversation (unless a field is handling it).
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (e.key === "Escape" && tag !== "TEXTAREA" && tag !== "INPUT") close();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [close]);

  // Until this device is enrolled, the only thing to do here is set it up; and
  // after an organization was created here, its key file is acknowledged first.
  if (orgKeyNotice || (status && status.state !== "enrolled")) return <Onboarding />;

  if (route.redirect != null) return <Navigate to={route.redirect} replace />;

  const active = conversations.find((c) => c.conversation_id === activeId) ?? null;

  return (
    <div className="flex-1 flex min-w-0 relative">
      <ConversationList section={route.section} filter={route.filter} />
      {active ? (
        <ChatPane conversation={active} />
      ) : (
        <section className="flex-1 min-w-0">
          <EmptyState
            icon={<MessagesSquare size={40} strokeWidth={1.5} />}
            title="Select a conversation"
            description={`You are ${status?.display_name ?? ""} in ${
              status?.org_name ?? "your organization"
            }, with ${plural(peers.length, "device")} connected. Messages to people who are offline wait on this computer and are delivered when they are reachable.`}
          />
        </section>
      )}
      {error && (
        <div className="absolute left-1/2 -translate-x-1/2 bottom-4 z-50 max-w-[560px] flex items-center gap-3 rounded-xl bg-surface border border-danger/40 shadow-[var(--shadow)] px-4 py-2.5 text-[13px]">
          <span className="text-danger selectable">{error}</span>
          <button
            type="button"
            title="Dismiss"
            onClick={() => setError(null)}
            className="h-6 w-6 rounded-md grid place-items-center text-muted hover:bg-[var(--surface-2)]"
          >
            <X size={14} />
          </button>
        </div>
      )}
    </div>
  );
}
