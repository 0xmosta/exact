  var recordString = Function.prototype.call.bind(Object.prototype.toString);

  function flatReply(value, mode) {
    if (value === null) return true;
    var type = typeof value;
    if (type === "string") return value.length < 65536;
    if (type !== "object") return type !== "function" && type !== "bigint";
    if (proxies.has(value) || !Array.isArray(value) || protoOf(value) !== Array.prototype || hasOwn(value, "toJSON"))
      return false;

    var budget = 4096;
    for (var i = 0; i < value.length; i++) {
      if (mode === "bounded" && budget === 0) return true;
      var row;
      if (mode === "bounded") row = value[i];
      else {
        var entry = describe(value, i);
        if (!entry || !("value" in entry)) return false;
        row = entry.value;
      }
      if (
        row === null ||
        typeof row !== "object" ||
        proxies.has(row) ||
        protoOf(row) !== Object.prototype ||
        !Object.isExtensible(row)
      ) return false;

      if (mode === "bounded") {
        if (hasOwn(row, "toJSON")) return false;
        var values = Object.values(row);
        for (var j = 0; j < values.length && budget > 0; j++, budget--) {
          var item = values[j], kind = typeof item;
          if ((kind === "string" && item.length >= 65536) ||
              kind === "function" || kind === "bigint" || (kind === "object" && item !== null)) return false;
        }
      } else {
        var descriptors = mode === "bulk" ? Object.getOwnPropertyDescriptors(row) : null;
        var keys = Reflect.ownKeys(descriptors || row);
        for (var j = 0; j < keys.length; j++) {
          var key = keys[j];
          if (typeof key === "symbol" || key === "toJSON") return false;
          var field = descriptors ? descriptors[key] : describe(row, key);
          if (!("value" in field)) return false;
          var item = field.value, kind = typeof item;
          if ((kind === "string" && item.length >= 65536) ||
              kind === "function" || kind === "bigint" || (kind === "object" && item !== null)) return false;
        }
        if (recordString(row) !== "[object Object]") return false;
      }
    }
    return true;
  }
