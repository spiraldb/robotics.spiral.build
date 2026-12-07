export default {
  fetch(request, env) {
    const url = new URL(request.url);
    url.host = new URL(env.CLOUD_RUN_ORIGIN).host;
    const upstream = new Request(url, request);
    upstream.headers.set("Host", url.host);
    return fetch(upstream, { redirect: "manual" });
  },
};
