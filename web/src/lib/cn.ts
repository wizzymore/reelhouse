import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/** Join class values and let later Tailwind classes override earlier ones. */
export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}

export type { ClassValue };
