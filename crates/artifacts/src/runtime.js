(function () {
  const waiting = new Map();
  let counter = 0;

  window.addEventListener("message", function (event) {
    const reply = event.data;

    if (event.source !== window.parent || !reply) {
      return;
    }

    if (reply.mycelium === "location-reply") {
      answerLocation(reply);
      return;
    }

    if (reply.mycelium === "orientation-reply") {
      window.dispatchEvent(new DeviceOrientationEvent(reply.type, reply.reading));
      return;
    }

    if (reply.mycelium !== "data-reply") {
      return;
    }

    const settle = waiting.get(reply.id);
    waiting.delete(reply.id);

    if (settle) {
      settle(reply);
    }
  });

  function ask(request) {
    return new Promise(function (settle) {
      counter += 1;
      waiting.set(counter, settle);
      window.parent.postMessage(Object.assign({ mycelium: "data", id: counter }, request), "*");
    }).then(function (reply) {
      if (reply.status < 200 || reply.status > 299) {
        const message = reply.body && reply.body.message ? reply.body.message : "The data store could not be reached. Try again in a minute.";

        throw new Error(message);
      }

      return reply.body;
    });
  }

  const locating = new Map();

  function answerLocation(reply) {
    const listener = locating.get(reply.id);

    if (!listener) {
      return;
    }

    if (listener.once) {
      locating.delete(reply.id);
    }

    if (reply.error) {
      if (listener.failure) {
        listener.failure(Object.assign({ PERMISSION_DENIED: 1, POSITION_UNAVAILABLE: 2, TIMEOUT: 3 }, reply.error));
      }

      return;
    }

    listener.success(reply.position);
  }

  function locate(op, success, failure, options) {
    counter += 1;
    locating.set(counter, { success: success, failure: failure, once: op === "once" });
    const wanted = options || {};
    window.parent.postMessage({
      mycelium: "location",
      op: op,
      id: counter,
      options: { enableHighAccuracy: Boolean(wanted.enableHighAccuracy), timeout: wanted.timeout, maximumAge: wanted.maximumAge },
    }, "*");

    return counter;
  }

  if (navigator.geolocation) {
    navigator.geolocation.getCurrentPosition = function (success, failure, options) {
      locate("once", success, failure, options);
    };
    navigator.geolocation.watchPosition = function (success, failure, options) {
      return locate("watch", success, failure, options);
    };
    navigator.geolocation.clearWatch = function (id) {
      if (locating.delete(id)) {
        window.parent.postMessage({ mycelium: "location", op: "clear", id: id }, "*");
      }
    };
  }

  navigator.vibrate = function (pattern) {
    window.parent.postMessage({ mycelium: "vibrate", pattern: pattern }, "*");
    return true;
  };

  const listen = window.addEventListener;
  let orienting = false;
  window.addEventListener = function (type) {
    if (!orienting && (type === "deviceorientation" || type === "deviceorientationabsolute")) {
      orienting = true;
      window.parent.postMessage({ mycelium: "orientation" }, "*");
    }

    return listen.apply(this, arguments);
  };

  window.mycelium = {
    data: {
      list: function () {
        return ask({ op: "list" });
      },
      set: function (key, value) {
        return ask({ op: "set", key: key, value: value });
      },
    },
    device: {
      list: function () {
        return ask({ op: "list", store: "device" });
      },
      set: function (key, value) {
        return ask({ op: "set", store: "device", key: key, value: value });
      },
    },
  };
})();
