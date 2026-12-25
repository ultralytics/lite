// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { Loader2Icon } from "lucide-react";
import type * as React from "react";

import { cn } from "@/lib/utils";

function Spinner({ className, ...props }: React.ComponentProps<"svg">) {
  return (
    <Loader2Icon
      data-slot="spinner"
      role="status"
      aria-label="Loading"
      className={cn("size-4 animate-spin", className)}
      {...props}
    />
  );
}

// A wait that is over at once is never announced: the label fades in only for one still under way.
function Loading({ label }: { label: string }) {
  return (
    <div className="flex animate-in items-center gap-2 p-3 text-sm text-muted-foreground delay-200 fill-mode-both fade-in">
      <Spinner />
      {label}
    </div>
  );
}

export { Loading, Spinner };
