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

  let orienting = false;

  function orient(source) {
    if (orienting) {
      return;
    }

    orienting = true;
    const type = "ondeviceorientationabsolute" in window ? "deviceorientationabsolute" : "deviceorientation";
    window.addEventListener(type, function (event) {
      const reading = { alpha: event.alpha, beta: event.beta, gamma: event.gamma, absolute: event.absolute };
      source.postMessage({ mycelium: "orientation-reply", type: type, reading: reading }, "*");
    });
  }

  const watches = new Map();

  function locate(source, request) {
    const send = function (payload) {
      source.postMessage(Object.assign({ mycelium: "location-reply", id: request.id }, payload), "*");
    };
    const found = function (position) {
      const coords = position.coords;
      send({
        position: {
          timestamp: position.timestamp,
          coords: {
            latitude: coords.latitude, longitude: coords.longitude, accuracy: coords.accuracy, altitude: coords.altitude,
            altitudeAccuracy: coords.altitudeAccuracy, heading: coords.heading, speed: coords.speed,
          },
        },
      });
    };
    const failed = function (error) {
      send({ error: { code: error.code, message: error.message } });
    };

    if (request.op === "clear") {
      if (watches.has(request.id)) {
        navigator.geolocation.clearWatch(watches.get(request.id));
        watches.delete(request.id);
      }

      return;
    }

    if (!navigator.geolocation) {
      failed({ code: 2, message: "This browser cannot share a location." });
      return;
    }

    const wanted = request.options || {};
    const options = { enableHighAccuracy: Boolean(wanted.enableHighAccuracy) };

    if (typeof wanted.timeout === "number") {
      options.timeout = wanted.timeout;
    }

    if (typeof wanted.maximumAge === "number") {
      options.maximumAge = wanted.maximumAge;
    }

    if (request.op === "watch") {
      watches.set(request.id, navigator.geolocation.watchPosition(found, failed, options));
      return;
    }

    navigator.geolocation.getCurrentPosition(found, failed, options);
  }

  window.addEventListener("message", async function (event) {
    const request = event.data;

    if (event.source !== frame.contentWindow || !request) {
      return;
    }

    if (request.mycelium === "location") {
      locate(event.source, request);
      return;
    }

    if (request.mycelium === "orientation") {
      orient(event.source);
      return;
    }

    if (request.mycelium === "vibrate") {
      if (navigator.vibrate) {
        navigator.vibrate(request.pattern);
      }

      return;
    }

    if (request.mycelium !== "data") {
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
