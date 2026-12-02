// The one Node API windowChrome.test.tsx uses (tests run under Node). Declared here
// instead of adding @types/node, whose globals would leak into the browser code.
declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
}
