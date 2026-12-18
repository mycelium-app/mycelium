(function () {
  const frame = document.getElementById("artifact");
  const devicePrefix = "mycelium-data:";

  async function askServer(request) {
    let response;

    if (request.op === "set") {
      response = await fetch("/_data/" + encodeURIComponent(request.key), {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(request.value),
      });
    } else {
      response = await fetch("/_data");
    }

    const body = await response.json().catch(function () {
      return null;
    });

    return { status: response.status, body: body };
  }

  function askDevice(request) {
    if (request.op === "set") {
      const entry = { key: request.key, value: request.value, updated_at: new Date().toISOString() };
      window.localStorage.setItem(devicePrefix + request.key, JSON.stringify(entry));

      return { status: 200, body: entry };
    }

    const entries = [];

    for (let index = 0; index < window.localStorage.length; index += 1) {
      const name = window.localStorage.key(index);

      if (name && name.startsWith(devicePrefix)) {
        entries.push(JSON.parse(window.localStorage.getItem(name)));
      }
    }

    return { status: 200, body: entries };
  }

  window.addEventListener("message", async function (event) {
    const request = event.data;

    if (event.source !== frame.contentWindow || !request || request.mycelium !== "data") {
      return;
    }

    let reply = { status: 0, body: null };

    try {
      reply = request.store === "device" ? askDevice(request) : await askServer(request);
    } catch (error) {
      const refused = { message: "This browser did not let the page save on this device. Private browsing or a full disk can stop it." };
      reply = { status: 0, body: request.store === "device" ? refused : null };
    }

    event.source.postMessage({ mycelium: "data-reply", id: request.id, status: reply.status, body: reply.body }, "*");
  });
})();
