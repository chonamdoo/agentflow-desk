import { cn } from "cn";
import type * as React from "react";

export type DsIconName =
  | "board"
  | "think"
  | "roles"
  | "diff"
  | "queued"
  | "working"
  | "needs"
  | "blocked"
  | "paused"
  | "ready"
  | "pr"
  | "merged"
  | "aborting"
  | "cancelled"
  | "idle"
  | "person"
  | "backoff"
  | "ci"
  | "controller"
  | "search"
  | "close"
  | "plus"
  | "check"
  | "chevR"
  | "chevL"
  | "chevD"
  | "back"
  | "download"
  | "copy"
  | "theme"
  | "lock"
  | "shield"
  | "bell"
  | "filter"
  | "terminal"
  | "files"
  | "folder"
  | "stop"
  | "play"
  | "face"
  | "finger"
  | "qr"
  | "more"
  | "keyboard"
  | "warn"
  | "info"
  | "branch"
  | "layers";

type StrokeProps = {
  fill: "none";
  stroke: "currentColor";
  strokeWidth: number;
  strokeLinecap: "round";
  strokeLinejoin: "round";
};

const STROKE: StrokeProps = {
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.75,
  strokeLinecap: "round",
  strokeLinejoin: "round",
};

function iconBody(name: DsIconName): React.ReactNode {
  switch (name) {
    case "board":
      return (
        <>
          <path
            d="M3.6 5.2a1.8 1.8 0 0 1 1.8-1.8h13.2a1.8 1.8 0 0 1 1.8 1.8v13.6a1.8 1.8 0 0 1-1.8 1.8H5.4a1.8 1.8 0 0 1-1.8-1.8z"
            {...STROKE}
          />
          <path d="M9.9 3.4v17.2" {...STROKE} />
          <path d="M14.1 3.4v17.2" {...STROKE} />
        </>
      );
    case "think":
      return (
        <>
          <path
            d="M3.6 6.4a2.4 2.4 0 0 1 2.4-2.4h12a2.4 2.4 0 0 1 2.4 2.4v7.6a2.4 2.4 0 0 1-2.4 2.4h-7.3L6.6 20.4V16.4H6a2.4 2.4 0 0 1-2.4-2.4z"
            {...STROKE}
          />
          <path d="M7.6 8.6h8.8" {...STROKE} />
          <path d="M7.6 12.1h5.6" {...STROKE} />
        </>
      );
    case "roles":
      return (
        <>
          <path
            d="M2.8 9.4a2.3 2.3 0 0 1 2.3-2.3h8.4a2.3 2.3 0 0 1 2.3 2.3v5.2a2.3 2.3 0 0 1-2.3 2.3H8.9L5.5 20v-3.1h-.4a2.3 2.3 0 0 1-2.3-2.3z"
            {...STROKE}
          />
          <path
            d="M8.4 4.6a2.3 2.3 0 0 1 2.1-1.4h8.4a2.3 2.3 0 0 1 2.3 2.3v5.2a2.3 2.3 0 0 1-1.5 2.2"
            {...STROKE}
          />
        </>
      );
    case "diff":
      return (
        <>
          <path
            d="M5.4 4.6a2 2 0 0 1 2-2h5.9l5.3 5.3v11.5a2 2 0 0 1-2 2H7.4a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path d="M13.1 2.8v5.2h5.2" {...STROKE} />
          <path d="M8.9 14.6l2.4 2.4 4.1-4.6" {...STROKE} />
        </>
      );
    case "queued":
      return (
        <path
          d="M3.6 4.6a1.5 1.5 0 0 1 1.5-1.5h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5zm2.6 2.6v6.9a1.5 1.5 0 0 0 1.5 1.5h6.9v2.3a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5v-8a1.5 1.5 0 0 1 1.5-1.5z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "working":
      return (
        <path
          d="M12 2.8a9.2 9.2 0 1 0 9.2 9.2 1.4 1.4 0 0 0-2.8 0A6.4 6.4 0 1 1 12 5.6Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "needs":
      return (
        <path
          d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM10.75 6.6h2.5l-.45 6.6h-1.6ZM12 15.2a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "blocked":
      return (
        <path
          d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM6.9 10.6h10.2v2.8H6.9Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "paused":
      return (
        <path
          d="M7 3.4h3.2a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9H7a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Zm6.8 0H17a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9h-3.2a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "ready":
      return (
        <path
          d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM16.9 9.0l-1.95-1.95-4.35 4.35-1.55-1.55L7.1 11.8l3.5 3.5Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "pr":
    case "branch":
      return (
        <>
          <path
            d="M6.6 4.4a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm0 10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm10.8-10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Z"
            fill="currentColor"
            fillRule="evenodd"
          />
          <path d="M6.6 9.6v4.8" {...STROKE} />
          {name === "pr" && <path d="M14.8 7h-5.6" {...STROKE} />}
          <path d="M17.4 9.6c0 3.2-2.6 4.8-5.6 4.8" {...STROKE} />
        </>
      );
    case "merged":
      return (
        <>
          <path d="M5.2 4.2v4.3a4 4 0 0 0 4 4h5.4" {...STROKE} />
          <path d="M5.2 19.8v-4.6" {...STROKE} />
          <path d="M13.6 8.4l4.4 4.1-4.4 4.1Z" fill="currentColor" fillRule="evenodd" />
        </>
      );
    case "aborting":
      return (
        <path
          d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4Z"
          fill="none"
          stroke="currentColor"
          strokeWidth={2.4}
          strokeLinecap="round"
          strokeDasharray="3.2 3.6"
        />
      );
    case "cancelled":
      return (
        <path
          d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM9.1 7.1 12 10l2.9-2.9 2 2L14 12l2.9 2.9-2 2L12 14l-2.9 2.9-2-2L10 12 7.1 9.1Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "idle":
      return (
        <path
          d="M12 7.2a4.8 4.8 0 1 1 0 9.6 4.8 4.8 0 0 1 0-9.6Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "person":
      return (
        <>
          <path d="M12 3.4a4 4 0 1 1 0 8 4 4 0 0 1 0-8Z" fill="currentColor" fillRule="evenodd" />
          <path d="M4.4 20.6c0-4 3.4-7.2 7.6-7.2s7.6 3.2 7.6 7.2" {...STROKE} />
        </>
      );
    case "backoff":
      return (
        <>
          <path d="M3.4 17.6a8.6 8.6 0 1 1 17.2 0" {...STROKE} />
          <path d="M12 17.2 16 10.6" {...STROKE} />
          <path
            d="M12 15.6a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </>
      );
    case "ci":
      return (
        <>
          <path d="M6.4 3.2h11.2" {...STROKE} />
          <path d="M6.4 20.8h11.2" {...STROKE} />
          <path d="M7.8 3.2c0 4.4 4.2 5.8 4.2 8.8s-4.2 4.4-4.2 8.8" {...STROKE} />
          <path d="M16.2 3.2c0 4.4-4.2 5.8-4.2 8.8s4.2 4.4 4.2 8.8" {...STROKE} />
        </>
      );
    case "controller":
      return (
        <>
          <path d="M12 8.4a3.6 3.6 0 1 1 0 7.2 3.6 3.6 0 0 1 0-7.2Z" {...STROKE} />
          <path
            d="M12 2.6v2.4M12 19v2.4M2.6 12h2.4M19 12h2.4M5.4 5.4l1.7 1.7M16.9 16.9l1.7 1.7M18.6 5.4l-1.7 1.7M7.1 16.9l-1.7 1.7"
            {...STROKE}
          />
        </>
      );
    case "search":
      return (
        <>
          <path d="M10.6 3.6a7 7 0 1 1 0 14 7 7 0 0 1 0-14Z" {...STROKE} />
          <path d="M15.8 15.8 20.6 20.6" {...STROKE} />
        </>
      );
    case "close":
      return <path d="M5.6 5.6 18.4 18.4M18.4 5.6 5.6 18.4" {...STROKE} />;
    case "plus":
      return <path d="M12 4.6v14.8M4.6 12h14.8" {...STROKE} />;
    case "check":
      return <path d="M4.8 12.6 10 17.8 19.2 6.8" {...STROKE} />;
    case "chevR":
      return <path d="M9 4.8 16.2 12 9 19.2" {...STROKE} />;
    case "chevL":
      return <path d="M15 4.8 7.8 12 15 19.2" {...STROKE} />;
    case "chevD":
      return <path d="M4.8 9 12 16.2 19.2 9" {...STROKE} />;
    case "back":
      return (
        <>
          <path d="M20 12H4.6" {...STROKE} />
          <path d="M10.8 5.2 4 12l6.8 6.8" {...STROKE} />
        </>
      );
    case "download":
      return (
        <>
          <path d="M12 3.4v11.2" {...STROKE} />
          <path d="M7.4 10.6 12 15.2l4.6-4.6" {...STROKE} />
          <path d="M4.2 19.6h15.6" {...STROKE} />
        </>
      );
    case "copy":
      return (
        <>
          <path
            d="M8.6 8.6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path d="M15.4 6.6V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8.4a2 2 0 0 0 2 2h1.6" {...STROKE} />
        </>
      );
    case "theme":
      return (
        <>
          <path d="M12 3.4a8.6 8.6 0 1 1 0 17.2 8.6 8.6 0 0 1 0-17.2Z" {...STROKE} />
          <path d="M12 3.4a8.6 8.6 0 0 0 0 17.2Z" fill="currentColor" fillRule="evenodd" />
        </>
      );
    case "lock":
      return (
        <>
          <path
            d="M4.8 11.4a2 2 0 0 1 2-2h10.4a2 2 0 0 1 2 2v7.2a2 2 0 0 1-2 2H6.8a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path d="M8.2 9.4V7.2a3.8 3.8 0 0 1 7.6 0v2.2" {...STROKE} />
        </>
      );
    case "shield":
      return <path d="M12 2.8 20 6v6.4c0 4.6-3.2 8-8 9.2-4.8-1.2-8-4.6-8-9.2V6z" {...STROKE} />;
    case "bell":
      return (
        <>
          <path d="M6.6 16.4V10.8a5.4 5.4 0 0 1 10.8 0v5.6l1.6 2.2H5z" {...STROKE} />
          <path d="M9.9 18.6a2.2 2.2 0 0 0 4.2 0" {...STROKE} />
        </>
      );
    case "filter":
      return <path d="M3.8 6h16.4M6.8 12h10.4M10 18h4" {...STROKE} />;
    case "terminal":
      return (
        <>
          <path
            d="M2.8 5.4a2 2 0 0 1 2-2h14.4a2 2 0 0 1 2 2v13.2a2 2 0 0 1-2 2H4.8a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path d="M6.8 9.4 9.6 12l-2.8 2.6M12.6 15.2h4.6" {...STROKE} />
        </>
      );
    case "folder":
      return <path d="M3 6h6l2 2h10v11H3Z" {...STROKE} />;
    case "files":
      return (
        <path
          d="M3.6 5.2a1.8 1.8 0 0 1 1.8-1.8h3.9l2.1 3h7.2a1.8 1.8 0 0 1 1.8 1.8v10.6a1.8 1.8 0 0 1-1.8 1.8H5.4a1.8 1.8 0 0 1-1.8-1.8z"
          {...STROKE}
        />
      );
    case "stop":
      return (
        <path
          d="M5.4 7a1.6 1.6 0 0 1 1.6-1.6h10a1.6 1.6 0 0 1 1.6 1.6v10a1.6 1.6 0 0 1-1.6 1.6H7A1.6 1.6 0 0 1 5.4 17Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "play":
      return <path d="M7.6 5.2 18.4 12 7.6 18.8Z" fill="currentColor" fillRule="evenodd" />;
    case "face":
      return (
        <>
          <path
            d="M3.8 7.6a3.8 3.8 0 0 1 3.8-3.8h8.8a3.8 3.8 0 0 1 3.8 3.8v8.8a3.8 3.8 0 0 1-3.8 3.8H7.6a3.8 3.8 0 0 1-3.8-3.8z"
            {...STROKE}
          />
          <path
            d="M9 9.6a1.3 1.3 0 1 1 0 2.6 1.3 1.3 0 0 1 0-2.6Zm6 0a1.3 1.3 0 1 1 0 2.6 1.3 1.3 0 0 1 0-2.6Z"
            fill="currentColor"
            fillRule="evenodd"
          />
          <path d="M8.8 15.4c.9 1.1 1.9 1.6 3.2 1.6s2.3-.5 3.2-1.6" {...STROKE} />
        </>
      );
    case "finger":
      return (
        <>
          <path d="M4 11.6a8 8 0 0 1 16 0" {...STROKE} />
          <path d="M7.6 12a4.4 4.4 0 0 1 8.8 0v3.4" {...STROKE} />
          <path d="M11.4 12.4a.9.9 0 0 1 1.8 0v6.8" {...STROKE} />
          <path d="M8 16v4" {...STROKE} />
          <path d="M16.2 18.2v2.2" {...STROKE} />
        </>
      );
    case "qr":
      return (
        <>
          <path
            d="M3.4 5.4a2 2 0 0 1 2-2h3.2a2 2 0 0 1 2 2v3.2a2 2 0 0 1-2 2H5.4a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path
            d="M13.4 5.4a2 2 0 0 1 2-2h3.2a2 2 0 0 1 2 2v3.2a2 2 0 0 1-2 2h-3.2a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path
            d="M3.4 15.4a2 2 0 0 1 2-2h3.2a2 2 0 0 1 2 2v3.2a2 2 0 0 1-2 2H5.4a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path d="M13.6 13.6h2.8v2.8M20.6 13.6v2.8M17.8 20.6h2.8M13.6 19.4v1.2" {...STROKE} />
        </>
      );
    case "more":
      return (
        <path
          d="M5 10.2a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Zm7 0a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Zm7 0a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      );
    case "keyboard":
      return (
        <>
          <path
            d="M2.6 7a2 2 0 0 1 2-2h14.8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4.6a2 2 0 0 1-2-2z"
            {...STROKE}
          />
          <path
            d="M6.6 9.6h.02M10.2 9.6h.02M13.8 9.6h.02M17.4 9.6h.02M8.2 14.4h7.6"
            fill="none"
            stroke="currentColor"
            strokeWidth={2.1}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      );
    case "warn":
      return (
        <>
          <path d="M12 3.2 21.4 19.8H2.6z" {...STROKE} />
          <path d="M12 9.4v4.4" {...STROKE} />
          <path
            d="M12 15.9a1.4 1.4 0 1 1 0 2.8 1.4 1.4 0 0 1 0-2.8Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </>
      );
    case "info":
      return (
        <>
          <path d="M12 2.8a9.2 9.2 0 1 1 0 18.4 9.2 9.2 0 0 1 0-18.4Z" {...STROKE} />
          <path d="M12 11v6" {...STROKE} />
          <path
            d="M12 6.4a1.35 1.35 0 1 1 0 2.7 1.35 1.35 0 0 1 0-2.7Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </>
      );
    case "layers":
      return (
        <>
          <path d="M12 3.2 21 8l-9 4.8L3 8z" {...STROKE} />
          <path d="M3 12.8 12 17.6l9-4.8" {...STROKE} />
          <path d="M3 17.2 12 22l9-4.8" {...STROKE} />
        </>
      );
  }
}

export interface DsIconProps extends Omit<React.SVGProps<SVGSVGElement>, "children"> {
  name: DsIconName;
  size?: number | string;
}

export function DsIcon({ name, size, className, style, ...props }: DsIconProps) {
  const resolvedSize = typeof size === "number" ? `${size}px` : size;
  return (
    <svg
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
      data-slot="ds-icon"
      data-icon={name}
      className={cn("od-icon", className)}
      style={
        resolvedSize ? ({ "--od-icon-size": resolvedSize, ...style } as React.CSSProperties) : style
      }
      {...props}
    >
      {iconBody(name)}
    </svg>
  );
}
