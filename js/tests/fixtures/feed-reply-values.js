  function replyValue(seed, example) {
    function next() {
      seed ^= seed << 13;
      seed ^= seed >>> 17;
      seed ^= seed << 5;
      return seed >>> 0;
    }
    function token() {
      return "\u0000" + (next() % 4);
    }
    function record() {
      var value = { id: next(), text: token(), optional: undefined, ignored: Symbol("omitted") };
      value[token()] = token();
      return value;
    }
    function typed(summary) {
      return {
        id: next(), title: token(), summary: summary, category: "feed", author: "desk",
        rank: next(), available: (next() & 1) === 0, annotation: next() & 1 ? token() : null,
      };
    }
    function large() {
      return token()[0].repeat(65535) + "é";
    }
    function withRead() {
      var value = [{ item: token() }, { reads: 0 }];
      function read() {
        value[1].reads++;
      }
      if (example === "getter") {
        Object.defineProperty(value[0], "item", { enumerable: true, get: function () {
          read();
          return token();
        } });
      } else if (example === "proxy") {
        value[0] = new Proxy(value[0], { get: function (target, key) {
          if (key === "item") read();
          return target[key];
        } });
      } else {
        Object.defineProperty(value[0], "toJSON", { value: function () {
          read();
          return large();
        } });
      }
      return value;
    }
    switch (example) {
      case "records":
        return Array.from({ length: 1 + next() % 8 }, record);
      case "nested":
        return [record(), { child: [record(), [token(), undefined, Symbol("omitted")]] }];
      case "omitted":
        return [{ missing: undefined, symbol: Symbol("omitted"), action: function () {} }, [undefined, Symbol(), function () {}]];
      case "frozen":
        return [record(), Object.freeze({ nested: Object.freeze(record()) }), token()];
      case "boxed":
        return [record(), new String(token())];
      case "boxed-plain-prototype":
        return [record(), Object.setPrototypeOf(new String(token()), Object.prototype)];
      case "getter":
      case "proxy":
      case "toJSON":
        return withRead();
      case "typed":
        return [typed(token()), typed("a".repeat(65535))];
      case "large-early":
        return [typed(large()), typed(token())];
      case "large-late":
        return Array.from({ length: 530 }, function (_, i) {
          return typed(i === 529 ? large() : token());
        });
      default:
        throw new Error("unknown reply example " + example);
    }
  }
  global.__feedProperty = function (mode, seed, example) {
    global.__feedMode = mode;
    var text = ok(replyValue(Number(seed), example), true);
    cleanUp();
    return text;
  };
