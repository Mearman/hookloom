/**
 * The JSON object a harness writes to a hook's standard input.
 */

export type Payload = Readonly<Record<string, unknown>>;

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * Reads a hook input document.
 * @throws SyntaxError when the text is not JSON.
 * @throws TypeError when it is not a JSON object.
 */
export function parsePayload(text: string): Payload {
  const value: unknown = JSON.parse(text);
  if (!isRecord(value)) throw new TypeError("hook input must be a JSON object");

  return value;
}

/** The string at a top-level field, or `undefined` when the field is absent or not a string. */
export function stringField(payload: Payload, name: string): string | undefined {
  const value = payload[name];

  return typeof value === "string" ? value : undefined;
}

/** The tool call's arguments, empty when the payload describes no tool call. */
export function toolInput(payload: Payload): Readonly<Record<string, unknown>> {
  const input = payload["tool_input"];

  return isRecord(input) ? input : {};
}

/** A field named by a registry, read from the top level of the payload or failing that from the tool arguments, as text. Absent fields read as empty. */
export function namedField(payload: Payload, name: string): string {
  const value = payload[name] ?? toolInput(payload)[name];
  if (value === undefined || value === null) return "";

  return typeof value === "string" ? value : JSON.stringify(value);
}
