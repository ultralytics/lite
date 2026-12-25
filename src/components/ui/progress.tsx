// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

"use client";

import { Progress as ProgressPrimitive } from "@base-ui/react/progress";

import { SEMANTIC_PROGRESS_CLASSES, type SemanticTone } from "@/lib/semantic-styles";
import { cn } from "@/lib/utils";

function Progress({ className, children, value, ...props }: ProgressPrimitive.Root.Props) {
  return (
    <ProgressPrimitive.Root
      value={value}
      data-slot="progress"
      className={cn("flex flex-wrap gap-3", className)}
      {...props}
    >
      {children}
      <ProgressTrack>
        <ProgressIndicator />
      </ProgressTrack>
    </ProgressPrimitive.Root>
  );
}

function ProgressTrack({ className, ...props }: ProgressPrimitive.Track.Props) {
  return (
    // Its own layer: at a fractional position WebKit misses the last row of a shrinking fill, leaving a line behind.
    <ProgressPrimitive.Track
      className={cn(
        "relative flex h-1 w-full items-center overflow-x-hidden rounded-full bg-muted will-change-transform",
        className,
      )}
      data-slot="progress-track"
      {...props}
    />
  );
}

function ProgressIndicator({ className, ...props }: ProgressPrimitive.Indicator.Props) {
  return (
    <ProgressPrimitive.Indicator
      data-slot="progress-indicator"
      className={cn(
        "h-full bg-primary transition-[width,background-color] duration-500 ease-out motion-reduce:transition-none",
        className,
      )}
      {...props}
    />
  );
}

function ProgressLabel({ className, ...props }: ProgressPrimitive.Label.Props) {
  return (
    <ProgressPrimitive.Label className={cn("text-sm font-medium", className)} data-slot="progress-label" {...props} />
  );
}

function ProgressValue({ className, ...props }: ProgressPrimitive.Value.Props) {
  return (
    <ProgressPrimitive.Value
      className={cn("ml-auto text-sm text-muted-foreground tabular-nums", className)}
      data-slot="progress-value"
      {...props}
    />
  );
}

// Capacity gets more urgent as it is spent; all consumers share these tones with status badges.
function Meter({ label, value, className }: { label: string; value: number; className?: string }) {
  const bounded = Math.max(0, Math.min(100, value));
  const tone: SemanticTone = bounded >= 90 ? "error" : bounded >= 75 ? "warning" : "success";
  return <Progress value={bounded} aria-label={label} className={cn(SEMANTIC_PROGRESS_CLASSES[tone], className)} />;
}

export { Meter, Progress, ProgressLabel, ProgressValue };
