/** The directory of this package, whether run from its sources or its bundles, which both sit one level inside it. */
import { fileURLToPath } from "node:url";

export const packageRoot: string = fileURLToPath(new URL("..", import.meta.url));
