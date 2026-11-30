/** The package version: the build replaces the identifier, and source run directly reports a development version. */
declare const HOOKLOOM_VERSION: string | undefined;

export const version: string = typeof HOOKLOOM_VERSION === "undefined" ? "0.0.0-development" : HOOKLOOM_VERSION;
