import index from "./src/index.html";

const server = Bun.serve({
  hostname: "127.0.0.1",
  port: Number(process.env.PORT ?? 3000),
  routes: { "/": index },
  development: true,
});
console.log("KsuSwitch WebUI", server.url.href);
