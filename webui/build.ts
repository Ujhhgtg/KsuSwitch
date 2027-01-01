import { rm } from "node:fs/promises";

await rm("dist", { recursive: true, force: true });
const result = await Bun.build({
  entrypoints: ["src/index.html"],
  outdir: "dist",
  target: "browser",
  minify: true,
  publicPath: "./",
  define: { "process.env.NODE_ENV": '"production"' },
});
if (!result.success) {
  console.error(...result.logs);
  process.exit(1);
}
