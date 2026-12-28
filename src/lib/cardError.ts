/** The reason on a failed card. What the app itself wrote is translated; the words of a device, a driver or a server stay as they came. */
export function cardError(t: (k: string) => string, text: string): string {
  if (text === "The app was closed before this finished.") return t("The app was closed before this finished.");
  if (text === "The flash was cut off: the program that wrote it is no longer running. A new plan can start it again.") {
    return t("The flash was cut off: the program that wrote it is no longer running. A new plan can start it again.");
  }
  return text;
}
