/**
 * The vehicle types this app knows, as the bridge names them in `sample.frame` (HEARTBEAT.type). A boat and a
 * balance bot run the Rover firmware, and are a rover here.
 */
export type Vehicle = "copter" | "plane" | "rover";

export const VEHICLES: Vehicle[] = ["copter", "plane", "rover"];

/** The type of a linked vehicle, or "" for none and for one this app has no screens for. */
export function asVehicle(frame: unknown): Vehicle | "" {
  return VEHICLES.find((v) => v === frame) ?? "";
}

/** The type to show: the linked vehicle's, or copter. */
export function vehicleOf(frame: unknown): Vehicle {
  return asVehicle(frame) || "copter";
}

/** ArduPilot's own names, not translated. */
export const VEHICLE_NAME: Record<Vehicle, string> = { copter: "Copter", plane: "Plane", rover: "Rover" };

/** Its part of the ArduPilot documentation. */
export function docsOf(vehicle: Vehicle): string {
  return `https://ardupilot.org/${vehicle}/docs`;
}
