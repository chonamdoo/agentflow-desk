(function () {
  const i = document.createElement("link").relList;
  if (i && i.supports && i.supports("modulepreload")) return;
  for (const u of document.querySelectorAll('link[rel="modulepreload"]')) c(u);
  new MutationObserver((u) => {
    for (const d of u)
      if (d.type === "childList")
        for (const h of d.addedNodes) h.tagName === "LINK" && h.rel === "modulepreload" && c(h);
  }).observe(document, { childList: !0, subtree: !0 });
  function r(u) {
    const d = {};
    return (
      u.integrity && (d.integrity = u.integrity),
      u.referrerPolicy && (d.referrerPolicy = u.referrerPolicy),
      u.crossOrigin === "use-credentials"
        ? (d.credentials = "include")
        : u.crossOrigin === "anonymous"
          ? (d.credentials = "omit")
          : (d.credentials = "same-origin"),
      d
    );
  }
  function c(u) {
    if (u.ep) return;
    u.ep = !0;
    const d = r(u);
    fetch(u.href, d);
  }
})();
function Xv(l) {
  return l && l.__esModule && Object.prototype.hasOwnProperty.call(l, "default") ? l.default : l;
}
var qj = { exports: {} };
var ou = {};
var Ef;
function PS() {
  if (Ef) return ou;
  Ef = 1;
  var l = Symbol.for("react.transitional.element"),
    i = Symbol.for("react.fragment");
  function r(c, u, d) {
    var h = null;
    if ((d !== void 0 && (h = "" + d), u.key !== void 0 && (h = "" + u.key), "key" in u)) {
      d = {};
      for (var x in u) x !== "key" && (d[x] = u[x]);
    } else d = u;
    return ((u = d.ref), { $$typeof: l, type: c, key: h, ref: u !== void 0 ? u : null, props: d });
  }
  return ((ou.Fragment = i), (ou.jsx = r), (ou.jsxs = r), ou);
}
var Pf;
function BS() {
  return (Pf || ((Pf = 1), (qj.exports = PS())), qj.exports);
}
var e = BS();
var Xj = { exports: {} };
var Ns = {};
var Bf;
function OS() {
  if (Bf) return Ns;
  Bf = 1;
  var l = Symbol.for("react.transitional.element"),
    i = Symbol.for("react.portal"),
    r = Symbol.for("react.fragment"),
    c = Symbol.for("react.strict_mode"),
    u = Symbol.for("react.profiler"),
    d = Symbol.for("react.consumer"),
    h = Symbol.for("react.context"),
    x = Symbol.for("react.forward_ref"),
    j = Symbol.for("react.suspense"),
    p = Symbol.for("react.memo"),
    y = Symbol.for("react.lazy"),
    g = Symbol.for("react.activity"),
    S = Symbol.iterator;
  function v(O) {
    return O === null || typeof O != "object"
      ? null
      : ((O = (S && O[S]) || O["@@iterator"]), typeof O == "function" ? O : null);
  }
  var k = {
      isMounted: function () {
        return !1;
      },
      enqueueForceUpdate: function () {},
      enqueueReplaceState: function () {},
      enqueueSetState: function () {},
    },
    A = Object.assign,
    z = {};
  function w(O, ne, ie) {
    (this.props = O), (this.context = ne), (this.refs = z), (this.updater = ie || k);
  }
  (w.prototype.isReactComponent = {}),
    (w.prototype.setState = function (O, ne) {
      if (typeof O != "object" && typeof O != "function" && O != null)
        throw Error(
          "takes an object of state variables to update or a function which returns an object of state variables.",
        );
      this.updater.enqueueSetState(this, O, ne, "setState");
    }),
    (w.prototype.forceUpdate = function (O) {
      this.updater.enqueueForceUpdate(this, O, "forceUpdate");
    });
  function N() {}
  N.prototype = w.prototype;
  function T(O, ne, ie) {
    (this.props = O), (this.context = ne), (this.refs = z), (this.updater = ie || k);
  }
  var D = (T.prototype = new N());
  (D.constructor = T), A(D, w.prototype), (D.isPureReactComponent = !0);
  var Z = Array.isArray;
  function H() {}
  var U = { H: null, A: null, T: null, S: null },
    W = Object.prototype.hasOwnProperty;
  function q(O, ne, ie) {
    var E = ie.ref;
    return { $$typeof: l, type: O, key: ne, ref: E !== void 0 ? E : null, props: ie };
  }
  function oe(O, ne) {
    return q(O.type, ne, O.props);
  }
  function J(O) {
    return typeof O == "object" && O !== null && O.$$typeof === l;
  }
  function se(O) {
    var ne = { "=": "=0", ":": "=2" };
    return (
      "$" +
      O.replace(/[=:]/g, function (ie) {
        return ne[ie];
      })
    );
  }
  var X = /\/+/g;
  function F(O, ne) {
    return typeof O == "object" && O !== null && O.key != null ? se("" + O.key) : ne.toString(36);
  }
  function de(O) {
    switch (O.status) {
      case "fulfilled":
        return O.value;
      case "rejected":
        throw O.reason;
      default:
        switch (
          (typeof O.status == "string"
            ? O.then(H, H)
            : ((O.status = "pending"),
              O.then(
                function (ne) {
                  O.status === "pending" && ((O.status = "fulfilled"), (O.value = ne));
                },
                function (ne) {
                  O.status === "pending" && ((O.status = "rejected"), (O.reason = ne));
                },
              )),
          O.status)
        ) {
          case "fulfilled":
            return O.value;
          case "rejected":
            throw O.reason;
        }
    }
    throw O;
  }
  function B(O, ne, ie, E, L) {
    var re = typeof O;
    (re === "undefined" || re === "boolean") && (O = null);
    var pe = !1;
    if (O === null) pe = !0;
    else
      switch (re) {
        case "bigint":
        case "string":
        case "number":
          pe = !0;
          break;
        case "object":
          switch (O.$$typeof) {
            case l:
            case i:
              pe = !0;
              break;
            case y:
              return ((pe = O._init), B(pe(O._payload), ne, ie, E, L));
          }
      }
    if (pe)
      return (
        (L = L(O)),
        (pe = E === "" ? "." + F(O, 0) : E),
        Z(L)
          ? ((ie = ""),
            pe != null && (ie = pe.replace(X, "$&/") + "/"),
            B(L, ne, ie, "", function (Xe) {
              return Xe;
            }))
          : L != null &&
            (J(L) &&
              (L = oe(
                L,
                ie +
                  (L.key == null || (O && O.key === L.key)
                    ? ""
                    : ("" + L.key).replace(X, "$&/") + "/") +
                  pe,
              )),
            ne.push(L)),
        1
      );
    pe = 0;
    var Be = E === "" ? "." : E + ":";
    if (Z(O))
      for (var Ke = 0; Ke < O.length; Ke++)
        (E = O[Ke]), (re = Be + F(E, Ke)), (pe += B(E, ne, ie, re, L));
    else if (((Ke = v(O)), typeof Ke == "function"))
      for (O = Ke.call(O), Ke = 0; !(E = O.next()).done; )
        (E = E.value), (re = Be + F(E, Ke++)), (pe += B(E, ne, ie, re, L));
    else if (re === "object") {
      if (typeof O.then == "function") return B(de(O), ne, ie, E, L);
      throw (
        (ne = String(O)),
        Error(
          "Objects are not valid as a React child (found: " +
            (ne === "[object Object]"
              ? "object with keys {" + Object.keys(O).join(", ") + "}"
              : ne) +
            "). If you meant to render a collection of children, use an array instead.",
        )
      );
    }
    return pe;
  }
  function Y(O, ne, ie) {
    if (O == null) return O;
    var E = [],
      L = 0;
    return (
      B(O, E, "", "", function (re) {
        return ne.call(ie, re, L++);
      }),
      E
    );
  }
  function Q(O) {
    if (O._status === -1) {
      var ne = O._result;
      (ne = ne()),
        ne.then(
          function (ie) {
            (O._status === 0 || O._status === -1) && ((O._status = 1), (O._result = ie));
          },
          function (ie) {
            (O._status === 0 || O._status === -1) && ((O._status = 2), (O._result = ie));
          },
        ),
        O._status === -1 && ((O._status = 0), (O._result = ne));
    }
    if (O._status === 1) return O._result.default;
    throw O._result;
  }
  var ee =
      typeof reportError == "function"
        ? reportError
        : function (O) {
            if (typeof window == "object" && typeof window.ErrorEvent == "function") {
              var ne = new window.ErrorEvent("error", {
                bubbles: !0,
                cancelable: !0,
                message:
                  typeof O == "object" && O !== null && typeof O.message == "string"
                    ? String(O.message)
                    : String(O),
                error: O,
              });
              if (!window.dispatchEvent(ne)) return;
            } else if (typeof process == "object" && typeof process.emit == "function") {
              process.emit("uncaughtException", O);
              return;
            }
            console.error(O);
          },
    ce = {
      map: Y,
      forEach: function (O, ne, ie) {
        Y(
          O,
          function () {
            ne.apply(this, arguments);
          },
          ie,
        );
      },
      count: function (O) {
        var ne = 0;
        return (
          Y(O, function () {
            ne++;
          }),
          ne
        );
      },
      toArray: function (O) {
        return (
          Y(O, function (ne) {
            return ne;
          }) || []
        );
      },
      only: function (O) {
        if (!J(O))
          throw Error("React.Children.only expected to receive a single React element child.");
        return O;
      },
    };
  return (
    (Ns.Activity = g),
    (Ns.Children = ce),
    (Ns.Component = w),
    (Ns.Fragment = r),
    (Ns.Profiler = u),
    (Ns.PureComponent = T),
    (Ns.StrictMode = c),
    (Ns.Suspense = j),
    (Ns.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE = U),
    (Ns.__COMPILER_RUNTIME = {
      __proto__: null,
      c: function (O) {
        return U.H.useMemoCache(O);
      },
    }),
    (Ns.cache = function (O) {
      return function () {
        return O.apply(null, arguments);
      };
    }),
    (Ns.cacheSignal = function () {
      return null;
    }),
    (Ns.cloneElement = function (O, ne, ie) {
      if (O == null) throw Error("The argument must be a React element, but you passed " + O + ".");
      var E = A({}, O.props),
        L = O.key;
      if (ne != null)
        for (re in (ne.key !== void 0 && (L = "" + ne.key), ne))
          !W.call(ne, re) ||
            re === "key" ||
            re === "__self" ||
            re === "__source" ||
            (re === "ref" && ne.ref === void 0) ||
            (E[re] = ne[re]);
      var re = arguments.length - 2;
      if (re === 1) E.children = ie;
      else if (1 < re) {
        for (var pe = Array(re), Be = 0; Be < re; Be++) pe[Be] = arguments[Be + 2];
        E.children = pe;
      }
      return q(O.type, L, E);
    }),
    (Ns.createContext = function (O) {
      return (
        (O = {
          $$typeof: h,
          _currentValue: O,
          _currentValue2: O,
          _threadCount: 0,
          Provider: null,
          Consumer: null,
        }),
        (O.Provider = O),
        (O.Consumer = { $$typeof: d, _context: O }),
        O
      );
    }),
    (Ns.createElement = function (O, ne, ie) {
      var E,
        L = {},
        re = null;
      if (ne != null)
        for (E in (ne.key !== void 0 && (re = "" + ne.key), ne))
          W.call(ne, E) && E !== "key" && E !== "__self" && E !== "__source" && (L[E] = ne[E]);
      var pe = arguments.length - 2;
      if (pe === 1) L.children = ie;
      else if (1 < pe) {
        for (var Be = Array(pe), Ke = 0; Ke < pe; Ke++) Be[Ke] = arguments[Ke + 2];
        L.children = Be;
      }
      if (O && O.defaultProps)
        for (E in ((pe = O.defaultProps), pe)) L[E] === void 0 && (L[E] = pe[E]);
      return q(O, re, L);
    }),
    (Ns.createRef = function () {
      return { current: null };
    }),
    (Ns.forwardRef = function (O) {
      return { $$typeof: x, render: O };
    }),
    (Ns.isValidElement = J),
    (Ns.lazy = function (O) {
      return { $$typeof: y, _payload: { _status: -1, _result: O }, _init: Q };
    }),
    (Ns.memo = function (O, ne) {
      return { $$typeof: p, type: O, compare: ne === void 0 ? null : ne };
    }),
    (Ns.startTransition = function (O) {
      var ne = U.T,
        ie = {};
      U.T = ie;
      try {
        var E = O(),
          L = U.S;
        L !== null && L(ie, E),
          typeof E == "object" && E !== null && typeof E.then == "function" && E.then(H, ee);
      } catch (re) {
        ee(re);
      } finally {
        ne !== null && ie.types !== null && (ne.types = ie.types), (U.T = ne);
      }
    }),
    (Ns.unstable_useCacheRefresh = function () {
      return U.H.useCacheRefresh();
    }),
    (Ns.use = function (O) {
      return U.H.use(O);
    }),
    (Ns.useActionState = function (O, ne, ie) {
      return U.H.useActionState(O, ne, ie);
    }),
    (Ns.useCallback = function (O, ne) {
      return U.H.useCallback(O, ne);
    }),
    (Ns.useContext = function (O) {
      return U.H.useContext(O);
    }),
    (Ns.useDebugValue = function () {}),
    (Ns.useDeferredValue = function (O, ne) {
      return U.H.useDeferredValue(O, ne);
    }),
    (Ns.useEffect = function (O, ne) {
      return U.H.useEffect(O, ne);
    }),
    (Ns.useEffectEvent = function (O) {
      return U.H.useEffectEvent(O);
    }),
    (Ns.useId = function () {
      return U.H.useId();
    }),
    (Ns.useImperativeHandle = function (O, ne, ie) {
      return U.H.useImperativeHandle(O, ne, ie);
    }),
    (Ns.useInsertionEffect = function (O, ne) {
      return U.H.useInsertionEffect(O, ne);
    }),
    (Ns.useLayoutEffect = function (O, ne) {
      return U.H.useLayoutEffect(O, ne);
    }),
    (Ns.useMemo = function (O, ne) {
      return U.H.useMemo(O, ne);
    }),
    (Ns.useOptimistic = function (O, ne) {
      return U.H.useOptimistic(O, ne);
    }),
    (Ns.useReducer = function (O, ne, ie) {
      return U.H.useReducer(O, ne, ie);
    }),
    (Ns.useRef = function (O) {
      return U.H.useRef(O);
    }),
    (Ns.useState = function (O) {
      return U.H.useState(O);
    }),
    (Ns.useSyncExternalStore = function (O, ne, ie) {
      return U.H.useSyncExternalStore(O, ne, ie);
    }),
    (Ns.useTransition = function () {
      return U.H.useTransition();
    }),
    (Ns.version = "19.2.0"),
    Ns
  );
}
var Of;
function Im() {
  return (Of || ((Of = 1), (Xj.exports = OS())), Xj.exports);
}
var React = Im();
const ReactDefault = Xv(React);
var $j = { exports: {} };
var du = {};
var _j = { exports: {} };
var ep = {};
var Lf;
function LS() {
  return (
    Lf ||
      ((Lf = 1),
      (function (l) {
        function i(B, Y) {
          var Q = B.length;
          B.push(Y);
          e: for (; 0 < Q; ) {
            var ee = (Q - 1) >>> 1,
              ce = B[ee];
            if (0 < u(ce, Y)) (B[ee] = Y), (B[Q] = ce), (Q = ee);
            else break e;
          }
        }
        function r(B) {
          return B.length === 0 ? null : B[0];
        }
        function c(B) {
          if (B.length === 0) return null;
          var Y = B[0],
            Q = B.pop();
          if (Q !== Y) {
            B[0] = Q;
            e: for (var ee = 0, ce = B.length, O = ce >>> 1; ee < O; ) {
              var ne = 2 * (ee + 1) - 1,
                ie = B[ne],
                E = ne + 1,
                L = B[E];
              if (0 > u(ie, Q))
                E < ce && 0 > u(L, ie)
                  ? ((B[ee] = L), (B[E] = Q), (ee = E))
                  : ((B[ee] = ie), (B[ne] = Q), (ee = ne));
              else if (E < ce && 0 > u(L, Q)) (B[ee] = L), (B[E] = Q), (ee = E);
              else break e;
            }
          }
          return Y;
        }
        function u(B, Y) {
          var Q = B.sortIndex - Y.sortIndex;
          return Q !== 0 ? Q : B.id - Y.id;
        }
        if (
          ((l.unstable_now = void 0),
          typeof performance == "object" && typeof performance.now == "function")
        ) {
          var d = performance;
          l.unstable_now = function () {
            return d.now();
          };
        } else {
          var h = Date,
            x = h.now();
          l.unstable_now = function () {
            return h.now() - x;
          };
        }
        var j = [],
          p = [],
          y = 1,
          g = null,
          S = 3,
          v = !1,
          k = !1,
          A = !1,
          z = !1,
          w = typeof setTimeout == "function" ? setTimeout : null,
          N = typeof clearTimeout == "function" ? clearTimeout : null,
          T = typeof setImmediate < "u" ? setImmediate : null;
        function D(B) {
          for (var Y = r(p); Y !== null; ) {
            if (Y.callback === null) c(p);
            else if (Y.startTime <= B) c(p), (Y.sortIndex = Y.expirationTime), i(j, Y);
            else break;
            Y = r(p);
          }
        }
        function Z(B) {
          if (((A = !1), D(B), !k))
            if (r(j) !== null) (k = !0), H || ((H = !0), se());
            else {
              var Y = r(p);
              Y !== null && de(Z, Y.startTime - B);
            }
        }
        var H = !1,
          U = -1,
          W = 5,
          q = -1;
        function oe() {
          return z ? !0 : !(l.unstable_now() - q < W);
        }
        function J() {
          if (((z = !1), H)) {
            var B = l.unstable_now();
            q = B;
            var Y = !0;
            try {
              e: {
                (k = !1), A && ((A = !1), N(U), (U = -1)), (v = !0);
                var Q = S;
                try {
                  t: {
                    for (D(B), g = r(j); g !== null && !(g.expirationTime > B && oe()); ) {
                      var ee = g.callback;
                      if (typeof ee == "function") {
                        (g.callback = null), (S = g.priorityLevel);
                        var ce = ee(g.expirationTime <= B);
                        if (((B = l.unstable_now()), typeof ce == "function")) {
                          (g.callback = ce), D(B), (Y = !0);
                          break t;
                        }
                        g === r(j) && c(j), D(B);
                      } else c(j);
                      g = r(j);
                    }
                    if (g !== null) Y = !0;
                    else {
                      var O = r(p);
                      O !== null && de(Z, O.startTime - B), (Y = !1);
                    }
                  }
                  break e;
                } finally {
                  (g = null), (S = Q), (v = !1);
                }
                Y = void 0;
              }
            } finally {
              Y ? se() : (H = !1);
            }
          }
        }
        var se;
        if (typeof T == "function")
          se = function () {
            T(J);
          };
        else if (typeof MessageChannel < "u") {
          var X = new MessageChannel(),
            F = X.port2;
          (X.port1.onmessage = J),
            (se = function () {
              F.postMessage(null);
            });
        } else
          se = function () {
            w(J, 0);
          };
        function de(B, Y) {
          U = w(function () {
            B(l.unstable_now());
          }, Y);
        }
        (l.unstable_IdlePriority = 5),
          (l.unstable_ImmediatePriority = 1),
          (l.unstable_LowPriority = 4),
          (l.unstable_NormalPriority = 3),
          (l.unstable_Profiling = null),
          (l.unstable_UserBlockingPriority = 2),
          (l.unstable_cancelCallback = function (B) {
            B.callback = null;
          }),
          (l.unstable_forceFrameRate = function (B) {
            0 > B || 125 < B
              ? console.error(
                  "forceFrameRate takes a positive int between 0 and 125, forcing frame rates higher than 125 fps is not supported",
                )
              : (W = 0 < B ? Math.floor(1e3 / B) : 5);
          }),
          (l.unstable_getCurrentPriorityLevel = function () {
            return S;
          }),
          (l.unstable_next = function (B) {
            switch (S) {
              case 1:
              case 2:
              case 3:
                var Y = 3;
                break;
              default:
                Y = S;
            }
            var Q = S;
            S = Y;
            try {
              return B();
            } finally {
              S = Q;
            }
          }),
          (l.unstable_requestPaint = function () {
            z = !0;
          }),
          (l.unstable_runWithPriority = function (B, Y) {
            switch (B) {
              case 1:
              case 2:
              case 3:
              case 4:
              case 5:
                break;
              default:
                B = 3;
            }
            var Q = S;
            S = B;
            try {
              return Y();
            } finally {
              S = Q;
            }
          }),
          (l.unstable_scheduleCallback = function (B, Y, Q) {
            var ee = l.unstable_now();
            switch (
              (typeof Q == "object" && Q !== null
                ? ((Q = Q.delay), (Q = typeof Q == "number" && 0 < Q ? ee + Q : ee))
                : (Q = ee),
              B)
            ) {
              case 1:
                var ce = -1;
                break;
              case 2:
                ce = 250;
                break;
              case 5:
                ce = 1073741823;
                break;
              case 4:
                ce = 1e4;
                break;
              default:
                ce = 5e3;
            }
            return (
              (ce = Q + ce),
              (B = {
                id: y++,
                callback: Y,
                priorityLevel: B,
                startTime: Q,
                expirationTime: ce,
                sortIndex: -1,
              }),
              Q > ee
                ? ((B.sortIndex = Q),
                  i(p, B),
                  r(j) === null && B === r(p) && (A ? (N(U), (U = -1)) : (A = !0), de(Z, Q - ee)))
                : ((B.sortIndex = ce), i(j, B), k || v || ((k = !0), H || ((H = !0), se()))),
              B
            );
          }),
          (l.unstable_shouldYield = oe),
          (l.unstable_wrapCallback = function (B) {
            var Y = S;
            return function () {
              var Q = S;
              S = Y;
              try {
                return B.apply(this, arguments);
              } finally {
                S = Q;
              }
            };
          });
      })(ep)),
    ep
  );
}
var Hf;
function HS() {
  return (Hf || ((Hf = 1), (_j.exports = LS())), _j.exports);
}
var tp = { exports: {} };
var Hi = {};
var Gf;
function GS() {
  if (Gf) return Hi;
  Gf = 1;
  var l = Im();
  function i(j) {
    var p = "https://react.dev/errors/" + j;
    if (1 < arguments.length) {
      p += "?args[]=" + encodeURIComponent(arguments[1]);
      for (var y = 2; y < arguments.length; y++) p += "&args[]=" + encodeURIComponent(arguments[y]);
    }
    return (
      "Minified React error #" +
      j +
      "; visit " +
      p +
      " for the full message or use the non-minified dev environment for full errors and additional helpful warnings."
    );
  }
  function r() {}
  var c = {
      d: {
        f: r,
        r: function () {
          throw Error(i(522));
        },
        D: r,
        C: r,
        L: r,
        m: r,
        X: r,
        S: r,
        M: r,
      },
      p: 0,
      findDOMNode: null,
    },
    u = Symbol.for("react.portal");
  function d(j, p, y) {
    var g = 3 < arguments.length && arguments[3] !== void 0 ? arguments[3] : null;
    return {
      $$typeof: u,
      key: g == null ? null : "" + g,
      children: j,
      containerInfo: p,
      implementation: y,
    };
  }
  var h = l.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE;
  function x(j, p) {
    if (j === "font") return "";
    if (typeof p == "string") return p === "use-credentials" ? p : "";
  }
  return (
    (Hi.__DOM_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE = c),
    (Hi.createPortal = function (j, p) {
      var y = 2 < arguments.length && arguments[2] !== void 0 ? arguments[2] : null;
      if (!p || (p.nodeType !== 1 && p.nodeType !== 9 && p.nodeType !== 11)) throw Error(i(299));
      return d(j, p, null, y);
    }),
    (Hi.flushSync = function (j) {
      var p = h.T,
        y = c.p;
      try {
        if (((h.T = null), (c.p = 2), j)) return j();
      } finally {
        (h.T = p), (c.p = y), c.d.f();
      }
    }),
    (Hi.preconnect = function (j, p) {
      typeof j == "string" &&
        (p
          ? ((p = p.crossOrigin),
            (p = typeof p == "string" ? (p === "use-credentials" ? p : "") : void 0))
          : (p = null),
        c.d.C(j, p));
    }),
    (Hi.prefetchDNS = function (j) {
      typeof j == "string" && c.d.D(j);
    }),
    (Hi.preinit = function (j, p) {
      if (typeof j == "string" && p && typeof p.as == "string") {
        var y = p.as,
          g = x(y, p.crossOrigin),
          S = typeof p.integrity == "string" ? p.integrity : void 0,
          v = typeof p.fetchPriority == "string" ? p.fetchPriority : void 0;
        y === "style"
          ? c.d.S(j, typeof p.precedence == "string" ? p.precedence : void 0, {
              crossOrigin: g,
              integrity: S,
              fetchPriority: v,
            })
          : y === "script" &&
            c.d.X(j, {
              crossOrigin: g,
              integrity: S,
              fetchPriority: v,
              nonce: typeof p.nonce == "string" ? p.nonce : void 0,
            });
      }
    }),
    (Hi.preinitModule = function (j, p) {
      if (typeof j == "string")
        if (typeof p == "object" && p !== null) {
          if (p.as == null || p.as === "script") {
            var y = x(p.as, p.crossOrigin);
            c.d.M(j, {
              crossOrigin: y,
              integrity: typeof p.integrity == "string" ? p.integrity : void 0,
              nonce: typeof p.nonce == "string" ? p.nonce : void 0,
            });
          }
        } else p == null && c.d.M(j);
    }),
    (Hi.preload = function (j, p) {
      if (typeof j == "string" && typeof p == "object" && p !== null && typeof p.as == "string") {
        var y = p.as,
          g = x(y, p.crossOrigin);
        c.d.L(j, y, {
          crossOrigin: g,
          integrity: typeof p.integrity == "string" ? p.integrity : void 0,
          nonce: typeof p.nonce == "string" ? p.nonce : void 0,
          type: typeof p.type == "string" ? p.type : void 0,
          fetchPriority: typeof p.fetchPriority == "string" ? p.fetchPriority : void 0,
          referrerPolicy: typeof p.referrerPolicy == "string" ? p.referrerPolicy : void 0,
          imageSrcSet: typeof p.imageSrcSet == "string" ? p.imageSrcSet : void 0,
          imageSizes: typeof p.imageSizes == "string" ? p.imageSizes : void 0,
          media: typeof p.media == "string" ? p.media : void 0,
        });
      }
    }),
    (Hi.preloadModule = function (j, p) {
      if (typeof j == "string")
        if (p) {
          var y = x(p.as, p.crossOrigin);
          c.d.m(j, {
            as: typeof p.as == "string" && p.as !== "script" ? p.as : void 0,
            crossOrigin: y,
            integrity: typeof p.integrity == "string" ? p.integrity : void 0,
          });
        } else c.d.m(j);
    }),
    (Hi.requestFormReset = function (j) {
      c.d.r(j);
    }),
    (Hi.unstable_batchedUpdates = function (j, p) {
      return j(p);
    }),
    (Hi.useFormState = function (j, p, y) {
      return h.H.useFormState(j, p, y);
    }),
    (Hi.useFormStatus = function () {
      return h.H.useHostTransitionStatus();
    }),
    (Hi.version = "19.2.0"),
    Hi
  );
}
var Yf;
function YS() {
  if (Yf) return tp.exports;
  Yf = 1;
  function l() {
    if (
      !(
        typeof __REACT_DEVTOOLS_GLOBAL_HOOK__ > "u" ||
        typeof __REACT_DEVTOOLS_GLOBAL_HOOK__.checkDCE != "function"
      )
    )
      try {
        __REACT_DEVTOOLS_GLOBAL_HOOK__.checkDCE(l);
      } catch (i) {
        console.error(i);
      }
  }
  return (l(), (tp.exports = GS()), tp.exports);
}
var Wf;
function WS() {
  if (Wf) return du;
  Wf = 1;
  var l = HS(),
    i = Im(),
    r = YS();
  function c(t) {
    var s = "https://react.dev/errors/" + t;
    if (1 < arguments.length) {
      s += "?args[]=" + encodeURIComponent(arguments[1]);
      for (var a = 2; a < arguments.length; a++) s += "&args[]=" + encodeURIComponent(arguments[a]);
    }
    return (
      "Minified React error #" +
      t +
      "; visit " +
      s +
      " for the full message or use the non-minified dev environment for full errors and additional helpful warnings."
    );
  }
  function u(t) {
    return !(!t || (t.nodeType !== 1 && t.nodeType !== 9 && t.nodeType !== 11));
  }
  function d(t) {
    var s = t,
      a = t;
    if (t.alternate) for (; s.return; ) s = s.return;
    else {
      t = s;
      do (s = t), (s.flags & 4098) !== 0 && (a = s.return), (t = s.return);
      while (t);
    }
    return s.tag === 3 ? a : null;
  }
  function h(t) {
    if (t.tag === 13) {
      var s = t.memoizedState;
      if ((s === null && ((t = t.alternate), t !== null && (s = t.memoizedState)), s !== null))
        return s.dehydrated;
    }
    return null;
  }
  function x(t) {
    if (t.tag === 31) {
      var s = t.memoizedState;
      if ((s === null && ((t = t.alternate), t !== null && (s = t.memoizedState)), s !== null))
        return s.dehydrated;
    }
    return null;
  }
  function j(t) {
    if (d(t) !== t) throw Error(c(188));
  }
  function p(t) {
    var s = t.alternate;
    if (!s) {
      if (((s = d(t)), s === null)) throw Error(c(188));
      return s !== t ? null : t;
    }
    for (var a = t, o = s; ; ) {
      var m = a.return;
      if (m === null) break;
      var f = m.alternate;
      if (f === null) {
        if (((o = m.return), o !== null)) {
          a = o;
          continue;
        }
        break;
      }
      if (m.child === f.child) {
        for (f = m.child; f; ) {
          if (f === a) return (j(m), t);
          if (f === o) return (j(m), s);
          f = f.sibling;
        }
        throw Error(c(188));
      }
      if (a.return !== o.return) (a = m), (o = f);
      else {
        for (var R = !1, V = m.child; V; ) {
          if (V === a) {
            (R = !0), (a = m), (o = f);
            break;
          }
          if (V === o) {
            (R = !0), (o = m), (a = f);
            break;
          }
          V = V.sibling;
        }
        if (!R) {
          for (V = f.child; V; ) {
            if (V === a) {
              (R = !0), (a = f), (o = m);
              break;
            }
            if (V === o) {
              (R = !0), (o = f), (a = m);
              break;
            }
            V = V.sibling;
          }
          if (!R) throw Error(c(189));
        }
      }
      if (a.alternate !== o) throw Error(c(190));
    }
    if (a.tag !== 3) throw Error(c(188));
    return a.stateNode.current === a ? t : s;
  }
  function y(t) {
    var s = t.tag;
    if (s === 5 || s === 26 || s === 27 || s === 6) return t;
    for (t = t.child; t !== null; ) {
      if (((s = y(t)), s !== null)) return s;
      t = t.sibling;
    }
    return null;
  }
  var g = Object.assign,
    S = Symbol.for("react.element"),
    v = Symbol.for("react.transitional.element"),
    k = Symbol.for("react.portal"),
    A = Symbol.for("react.fragment"),
    z = Symbol.for("react.strict_mode"),
    w = Symbol.for("react.profiler"),
    N = Symbol.for("react.consumer"),
    T = Symbol.for("react.context"),
    D = Symbol.for("react.forward_ref"),
    Z = Symbol.for("react.suspense"),
    H = Symbol.for("react.suspense_list"),
    U = Symbol.for("react.memo"),
    W = Symbol.for("react.lazy"),
    q = Symbol.for("react.activity"),
    oe = Symbol.for("react.memo_cache_sentinel"),
    J = Symbol.iterator;
  function se(t) {
    return t === null || typeof t != "object"
      ? null
      : ((t = (J && t[J]) || t["@@iterator"]), typeof t == "function" ? t : null);
  }
  var X = Symbol.for("react.client.reference");
  function F(t) {
    if (t == null) return null;
    if (typeof t == "function") return t.$$typeof === X ? null : t.displayName || t.name || null;
    if (typeof t == "string") return t;
    switch (t) {
      case A:
        return "Fragment";
      case w:
        return "Profiler";
      case z:
        return "StrictMode";
      case Z:
        return "Suspense";
      case H:
        return "SuspenseList";
      case q:
        return "Activity";
    }
    if (typeof t == "object")
      switch (t.$$typeof) {
        case k:
          return "Portal";
        case T:
          return t.displayName || "Context";
        case N:
          return (t._context.displayName || "Context") + ".Consumer";
        case D:
          var s = t.render;
          return (
            (t = t.displayName),
            t ||
              ((t = s.displayName || s.name || ""),
              (t = t !== "" ? "ForwardRef(" + t + ")" : "ForwardRef")),
            t
          );
        case U:
          return ((s = t.displayName || null), s !== null ? s : F(t.type) || "Memo");
        case W:
          (s = t._payload), (t = t._init);
          try {
            return F(t(s));
          } catch {}
      }
    return null;
  }
  var de = Array.isArray,
    B = i.__CLIENT_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE,
    Y = r.__DOM_INTERNALS_DO_NOT_USE_OR_WARN_USERS_THEY_CANNOT_UPGRADE,
    Q = { pending: !1, data: null, method: null, action: null },
    ee = [],
    ce = -1;
  function O(t) {
    return { current: t };
  }
  function ne(t) {
    0 > ce || ((t.current = ee[ce]), (ee[ce] = null), ce--);
  }
  function ie(t, s) {
    ce++, (ee[ce] = t.current), (t.current = s);
  }
  var E = O(null),
    L = O(null),
    re = O(null),
    pe = O(null);
  function Be(t, s) {
    switch ((ie(re, s), ie(L, t), ie(E, null), s.nodeType)) {
      case 9:
      case 11:
        t = (t = s.documentElement) && (t = t.namespaceURI) ? nf(t) : 0;
        break;
      default:
        if (((t = s.tagName), (s = s.namespaceURI))) (s = nf(s)), (t = lf(s, t));
        else
          switch (t) {
            case "svg":
              t = 1;
              break;
            case "math":
              t = 2;
              break;
            default:
              t = 0;
          }
    }
    ne(E), ie(E, t);
  }
  function Ke() {
    ne(E), ne(L), ne(re);
  }
  function Xe(t) {
    t.memoizedState !== null && ie(pe, t);
    var s = E.current,
      a = lf(s, t.type);
    s !== a && (ie(L, t), ie(E, a));
  }
  function Ge(t) {
    L.current === t && (ne(E), ne(L)), pe.current === t && (ne(pe), (iu._currentValue = Q));
  }
  var De, Re;
  function Le(t) {
    if (De === void 0)
      try {
        throw Error();
      } catch (a) {
        var s = a.stack.trim().match(/\n( *(at )?)/);
        (De = (s && s[1]) || ""),
          (Re =
            -1 <
            a.stack.indexOf(`
    at`)
              ? " (<anonymous>)"
              : -1 < a.stack.indexOf("@")
                ? "@unknown:0:0"
                : "");
      }
    return (
      `
` +
      De +
      t +
      Re
    );
  }
  var bt = !1;
  function Pe(t, s) {
    if (!t || bt) return "";
    bt = !0;
    var a = Error.prepareStackTrace;
    Error.prepareStackTrace = void 0;
    try {
      var o = {
        DetermineComponentFrameRoot: function () {
          try {
            if (s) {
              var $e = function () {
                throw Error();
              };
              if (
                (Object.defineProperty($e.prototype, "props", {
                  set: function () {
                    throw Error();
                  },
                }),
                typeof Reflect == "object" && Reflect.construct)
              ) {
                try {
                  Reflect.construct($e, []);
                } catch (Oe) {
                  var Te = Oe;
                }
                Reflect.construct(t, [], $e);
              } else {
                try {
                  $e.call();
                } catch (Oe) {
                  Te = Oe;
                }
                t.call($e.prototype);
              }
            } else {
              try {
                throw Error();
              } catch (Oe) {
                Te = Oe;
              }
              ($e = t()) && typeof $e.catch == "function" && $e.catch(function () {});
            }
          } catch (Oe) {
            if (Oe && Te && typeof Oe.stack == "string") return [Oe.stack, Te.stack];
          }
          return [null, null];
        },
      };
      o.DetermineComponentFrameRoot.displayName = "DetermineComponentFrameRoot";
      var m = Object.getOwnPropertyDescriptor(o.DetermineComponentFrameRoot, "name");
      m &&
        m.configurable &&
        Object.defineProperty(o.DetermineComponentFrameRoot, "name", {
          value: "DetermineComponentFrameRoot",
        });
      var f = o.DetermineComponentFrameRoot(),
        R = f[0],
        V = f[1];
      if (R && V) {
        var ue = R.split(`
`),
          we = V.split(`
`);
        for (m = o = 0; o < ue.length && !ue[o].includes("DetermineComponentFrameRoot"); ) o++;
        for (; m < we.length && !we[m].includes("DetermineComponentFrameRoot"); ) m++;
        if (o === ue.length || m === we.length)
          for (o = ue.length - 1, m = we.length - 1; 1 <= o && 0 <= m && ue[o] !== we[m]; ) m--;
        for (; 1 <= o && 0 <= m; o--, m--)
          if (ue[o] !== we[m]) {
            if (o !== 1 || m !== 1)
              do
                if ((o--, m--, 0 > m || ue[o] !== we[m])) {
                  var Ve =
                    `
` + ue[o].replace(" at new ", " at ");
                  return (
                    t.displayName &&
                      Ve.includes("<anonymous>") &&
                      (Ve = Ve.replace("<anonymous>", t.displayName)),
                    Ve
                  );
                }
              while (1 <= o && 0 <= m);
            break;
          }
      }
    } finally {
      (bt = !1), (Error.prepareStackTrace = a);
    }
    return (a = t ? t.displayName || t.name : "") ? Le(a) : "";
  }
  function jt(t, s) {
    switch (t.tag) {
      case 26:
      case 27:
      case 5:
        return Le(t.type);
      case 16:
        return Le("Lazy");
      case 13:
        return t.child !== s && s !== null ? Le("Suspense Fallback") : Le("Suspense");
      case 19:
        return Le("SuspenseList");
      case 0:
      case 15:
        return Pe(t.type, !1);
      case 11:
        return Pe(t.type.render, !1);
      case 1:
        return Pe(t.type, !0);
      case 31:
        return Le("Activity");
      default:
        return "";
    }
  }
  function He(t) {
    try {
      var s = "",
        a = null;
      do (s += jt(t, a)), (a = t), (t = t.return);
      while (t);
      return s;
    } catch (o) {
      return (
        `
Error generating stack: ` +
        o.message +
        `
` +
        o.stack
      );
    }
  }
  var Ee = Object.prototype.hasOwnProperty,
    lt = l.unstable_scheduleCallback,
    Me = l.unstable_cancelCallback,
    tt = l.unstable_shouldYield,
    it = l.unstable_requestPaint,
    ft = l.unstable_now,
    At = l.unstable_getCurrentPriorityLevel,
    Dt = l.unstable_ImmediatePriority,
    Mt = l.unstable_UserBlockingPriority,
    ze = l.unstable_NormalPriority,
    st = l.unstable_LowPriority,
    gt = l.unstable_IdlePriority,
    le = l.log,
    me = l.unstable_setDisableYieldValue,
    et = null,
    at = null;
  function It(t) {
    if ((typeof le == "function" && me(t), at && typeof at.setStrictMode == "function"))
      try {
        at.setStrictMode(et, t);
      } catch {}
  }
  var pt = Math.clz32 ? Math.clz32 : Ze,
    St = Math.log,
    Et = Math.LN2;
  function Ze(t) {
    return ((t >>>= 0), t === 0 ? 32 : (31 - ((St(t) / Et) | 0)) | 0);
  }
  var Ie = 256,
    Ce = 262144,
    Je = 4194304;
  function be(t) {
    var s = t & 42;
    if (s !== 0) return s;
    switch (t & -t) {
      case 1:
        return 1;
      case 2:
        return 2;
      case 4:
        return 4;
      case 8:
        return 8;
      case 16:
        return 16;
      case 32:
        return 32;
      case 64:
        return 64;
      case 128:
        return 128;
      case 256:
      case 512:
      case 1024:
      case 2048:
      case 4096:
      case 8192:
      case 16384:
      case 32768:
      case 65536:
      case 131072:
        return t & 261888;
      case 262144:
      case 524288:
      case 1048576:
      case 2097152:
        return t & 3932160;
      case 4194304:
      case 8388608:
      case 16777216:
      case 33554432:
        return t & 62914560;
      case 67108864:
        return 67108864;
      case 134217728:
        return 134217728;
      case 268435456:
        return 268435456;
      case 536870912:
        return 536870912;
      case 1073741824:
        return 0;
      default:
        return t;
    }
  }
  function kt(t, s, a) {
    var o = t.pendingLanes;
    if (o === 0) return 0;
    var m = 0,
      f = t.suspendedLanes,
      R = t.pingedLanes;
    t = t.warmLanes;
    var V = o & 134217727;
    return (
      V !== 0
        ? ((o = V & ~f),
          o !== 0
            ? (m = be(o))
            : ((R &= V), R !== 0 ? (m = be(R)) : a || ((a = V & ~t), a !== 0 && (m = be(a)))))
        : ((V = o & ~f),
          V !== 0
            ? (m = be(V))
            : R !== 0
              ? (m = be(R))
              : a || ((a = o & ~t), a !== 0 && (m = be(a)))),
      m === 0
        ? 0
        : s !== 0 &&
            s !== m &&
            (s & f) === 0 &&
            ((f = m & -m), (a = s & -s), f >= a || (f === 32 && (a & 4194048) !== 0))
          ? s
          : m
    );
  }
  function ye(t, s) {
    return (t.pendingLanes & ~(t.suspendedLanes & ~t.pingedLanes) & s) === 0;
  }
  function ot(t, s) {
    switch (t) {
      case 1:
      case 2:
      case 4:
      case 8:
      case 64:
        return s + 250;
      case 16:
      case 32:
      case 128:
      case 256:
      case 512:
      case 1024:
      case 2048:
      case 4096:
      case 8192:
      case 16384:
      case 32768:
      case 65536:
      case 131072:
      case 262144:
      case 524288:
      case 1048576:
      case 2097152:
        return s + 5e3;
      case 4194304:
      case 8388608:
      case 16777216:
      case 33554432:
        return -1;
      case 67108864:
      case 134217728:
      case 268435456:
      case 536870912:
      case 1073741824:
        return -1;
      default:
        return -1;
    }
  }
  function dt() {
    var t = Je;
    return ((Je <<= 1), (Je & 62914560) === 0 && (Je = 4194304), t);
  }
  function ct(t) {
    for (var s = [], a = 0; 31 > a; a++) s.push(t);
    return s;
  }
  function Jt(t, s) {
    (t.pendingLanes |= s),
      s !== 268435456 && ((t.suspendedLanes = 0), (t.pingedLanes = 0), (t.warmLanes = 0));
  }
  function cs(t, s, a, o, m, f) {
    var R = t.pendingLanes;
    (t.pendingLanes = a),
      (t.suspendedLanes = 0),
      (t.pingedLanes = 0),
      (t.warmLanes = 0),
      (t.expiredLanes &= a),
      (t.entangledLanes &= a),
      (t.errorRecoveryDisabledLanes &= a),
      (t.shellSuspendCounter = 0);
    var V = t.entanglements,
      ue = t.expirationTimes,
      we = t.hiddenUpdates;
    for (a = R & ~a; 0 < a; ) {
      var Ve = 31 - pt(a),
        $e = 1 << Ve;
      (V[Ve] = 0), (ue[Ve] = -1);
      var Te = we[Ve];
      if (Te !== null)
        for (we[Ve] = null, Ve = 0; Ve < Te.length; Ve++) {
          var Oe = Te[Ve];
          Oe !== null && (Oe.lane &= -536870913);
        }
      a &= ~$e;
    }
    o !== 0 && Bs(t, o, 0),
      f !== 0 && m === 0 && t.tag !== 0 && (t.suspendedLanes |= f & ~(R & ~s));
  }
  function Bs(t, s, a) {
    (t.pendingLanes |= s), (t.suspendedLanes &= ~s);
    var o = 31 - pt(s);
    (t.entangledLanes |= s), (t.entanglements[o] = t.entanglements[o] | 1073741824 | (a & 261930));
  }
  function Ds(t, s) {
    var a = (t.entangledLanes |= s);
    for (t = t.entanglements; a; ) {
      var o = 31 - pt(a),
        m = 1 << o;
      (m & s) | (t[o] & s) && (t[o] |= s), (a &= ~m);
    }
  }
  function Vs(t, s) {
    var a = s & -s;
    return ((a = (a & 42) !== 0 ? 1 : ts(a)), (a & (t.suspendedLanes | s)) !== 0 ? 0 : a);
  }
  function ts(t) {
    switch (t) {
      case 2:
        t = 1;
        break;
      case 8:
        t = 4;
        break;
      case 32:
        t = 16;
        break;
      case 256:
      case 512:
      case 1024:
      case 2048:
      case 4096:
      case 8192:
      case 16384:
      case 32768:
      case 65536:
      case 131072:
      case 262144:
      case 524288:
      case 1048576:
      case 2097152:
      case 4194304:
      case 8388608:
      case 16777216:
      case 33554432:
        t = 128;
        break;
      case 268435456:
        t = 134217728;
        break;
      default:
        t = 0;
    }
    return t;
  }
  function Os(t) {
    return ((t &= -t), 2 < t ? (8 < t ? ((t & 134217727) !== 0 ? 32 : 268435456) : 8) : 2);
  }
  function yn() {
    var t = Y.p;
    return t !== 0 ? t : ((t = window.event), t === void 0 ? 32 : Mf(t.type));
  }
  function Ys(t, s) {
    var a = Y.p;
    try {
      return ((Y.p = t), s());
    } finally {
      Y.p = a;
    }
  }
  var Ft = Math.random().toString(36).slice(2),
    _t = "__reactFiber$" + Ft,
    es = "__reactProps$" + Ft,
    zs = "__reactContainer$" + Ft,
    fs = "__reactEvents$" + Ft,
    wn = "__reactListeners$" + Ft,
    Ks = "__reactHandles$" + Ft,
    ys = "__reactResources$" + Ft,
    Ls = "__reactMarker$" + Ft;
  function jn(t) {
    delete t[_t], delete t[es], delete t[fs], delete t[wn], delete t[Ks];
  }
  function Qt(t) {
    var s = t[_t];
    if (s) return s;
    for (var a = t.parentNode; a; ) {
      if ((s = a[zs] || a[_t])) {
        if (((a = s.alternate), s.child !== null || (a !== null && a.child !== null)))
          for (t = hf(t); t !== null; ) {
            if ((a = t[_t])) return a;
            t = hf(t);
          }
        return s;
      }
      (t = a), (a = t.parentNode);
    }
    return null;
  }
  function Ue(t) {
    if ((t = t[_t] || t[zs])) {
      var s = t.tag;
      if (s === 5 || s === 6 || s === 13 || s === 31 || s === 26 || s === 27 || s === 3) return t;
    }
    return null;
  }
  function ht(t) {
    var s = t.tag;
    if (s === 5 || s === 26 || s === 27 || s === 6) return t.stateNode;
    throw Error(c(33));
  }
  function Gt(t) {
    var s = t[ys];
    return (s || (s = t[ys] = { hoistableStyles: new Map(), hoistableScripts: new Map() }), s);
  }
  function Ot(t) {
    t[Ls] = !0;
  }
  var vs = new Set(),
    Mn = {};
  function _s(t, s) {
    xs(t, s), xs(t + "Capture", s);
  }
  function xs(t, s) {
    for (Mn[t] = s, t = 0; t < s.length; t++) vs.add(s[t]);
  }
  var Yt = RegExp(
      "^[:A-Z_a-z\\u00C0-\\u00D6\\u00D8-\\u00F6\\u00F8-\\u02FF\\u0370-\\u037D\\u037F-\\u1FFF\\u200C-\\u200D\\u2070-\\u218F\\u2C00-\\u2FEF\\u3001-\\uD7FF\\uF900-\\uFDCF\\uFDF0-\\uFFFD][:A-Z_a-z\\u00C0-\\u00D6\\u00D8-\\u00F6\\u00F8-\\u02FF\\u0370-\\u037D\\u037F-\\u1FFF\\u200C-\\u200D\\u2070-\\u218F\\u2C00-\\u2FEF\\u3001-\\uD7FF\\uF900-\\uFDCF\\uFDF0-\\uFFFD\\-.0-9\\u00B7\\u0300-\\u036F\\u203F-\\u2040]*$",
    ),
    en = {},
    Rs = {};
  function nn(t) {
    return Ee.call(Rs, t)
      ? !0
      : Ee.call(en, t)
        ? !1
        : Yt.test(t)
          ? (Rs[t] = !0)
          : ((en[t] = !0), !1);
  }
  function tn(t, s, a) {
    if (nn(s))
      if (a === null) t.removeAttribute(s);
      else {
        switch (typeof a) {
          case "undefined":
          case "function":
          case "symbol":
            t.removeAttribute(s);
            return;
          case "boolean":
            var o = s.toLowerCase().slice(0, 5);
            if (o !== "data-" && o !== "aria-") {
              t.removeAttribute(s);
              return;
            }
        }
        t.setAttribute(s, "" + a);
      }
  }
  function Ws(t, s, a) {
    if (a === null) t.removeAttribute(s);
    else {
      switch (typeof a) {
        case "undefined":
        case "function":
        case "symbol":
        case "boolean":
          t.removeAttribute(s);
          return;
      }
      t.setAttribute(s, "" + a);
    }
  }
  function ln(t, s, a, o) {
    if (o === null) t.removeAttribute(a);
    else {
      switch (typeof o) {
        case "undefined":
        case "function":
        case "symbol":
        case "boolean":
          t.removeAttribute(a);
          return;
      }
      t.setAttributeNS(s, a, "" + o);
    }
  }
  function je(t) {
    switch (typeof t) {
      case "bigint":
      case "boolean":
      case "number":
      case "string":
      case "undefined":
        return t;
      case "object":
        return t;
      default:
        return "";
    }
  }
  function ge(t) {
    var s = t.type;
    return (t = t.nodeName) && t.toLowerCase() === "input" && (s === "checkbox" || s === "radio");
  }
  function zt(t, s, a) {
    var o = Object.getOwnPropertyDescriptor(t.constructor.prototype, s);
    if (
      !t.hasOwnProperty(s) &&
      typeof o < "u" &&
      typeof o.get == "function" &&
      typeof o.set == "function"
    ) {
      var m = o.get,
        f = o.set;
      return (
        Object.defineProperty(t, s, {
          configurable: !0,
          get: function () {
            return m.call(this);
          },
          set: function (R) {
            (a = "" + R), f.call(this, R);
          },
        }),
        Object.defineProperty(t, s, { enumerable: o.enumerable }),
        {
          getValue: function () {
            return a;
          },
          setValue: function (R) {
            a = "" + R;
          },
          stopTracking: function () {
            (t._valueTracker = null), delete t[s];
          },
        }
      );
    }
  }
  function Cs(t) {
    if (!t._valueTracker) {
      var s = ge(t) ? "checked" : "value";
      t._valueTracker = zt(t, s, "" + t[s]);
    }
  }
  function js(t) {
    if (!t) return !1;
    var s = t._valueTracker;
    if (!s) return !0;
    var a = s.getValue(),
      o = "";
    return (
      t && (o = ge(t) ? (t.checked ? "true" : "false") : t.value),
      (t = o),
      t !== a ? (s.setValue(t), !0) : !1
    );
  }
  function an(t) {
    if (((t = t || (typeof document < "u" ? document : void 0)), typeof t > "u")) return null;
    try {
      return t.activeElement || t.body;
    } catch {
      return t.body;
    }
  }
  var Rt = /[\n"\\]/g;
  function Hs(t) {
    return t.replace(Rt, function (s) {
      return "\\" + s.charCodeAt(0).toString(16) + " ";
    });
  }
  function ps(t, s, a, o, m, f, R, V) {
    (t.name = ""),
      R != null && typeof R != "function" && typeof R != "symbol" && typeof R != "boolean"
        ? (t.type = R)
        : t.removeAttribute("type"),
      s != null
        ? R === "number"
          ? ((s === 0 && t.value === "") || t.value != s) && (t.value = "" + je(s))
          : t.value !== "" + je(s) && (t.value = "" + je(s))
        : (R !== "submit" && R !== "reset") || t.removeAttribute("value"),
      s != null
        ? cl(t, R, je(s))
        : a != null
          ? cl(t, R, je(a))
          : o != null && t.removeAttribute("value"),
      m == null && f != null && (t.defaultChecked = !!f),
      m != null && (t.checked = m && typeof m != "function" && typeof m != "symbol"),
      V != null && typeof V != "function" && typeof V != "symbol" && typeof V != "boolean"
        ? (t.name = "" + je(V))
        : t.removeAttribute("name");
  }
  function Rn(t, s, a, o, m, f, R, V) {
    if (
      (f != null &&
        typeof f != "function" &&
        typeof f != "symbol" &&
        typeof f != "boolean" &&
        (t.type = f),
      s != null || a != null)
    ) {
      if (!((f !== "submit" && f !== "reset") || s != null)) {
        Cs(t);
        return;
      }
      (a = a != null ? "" + je(a) : ""),
        (s = s != null ? "" + je(s) : a),
        V || s === t.value || (t.value = s),
        (t.defaultValue = s);
    }
    (o = o ?? m),
      (o = typeof o != "function" && typeof o != "symbol" && !!o),
      (t.checked = V ? t.checked : !!o),
      (t.defaultChecked = !!o),
      R != null &&
        typeof R != "function" &&
        typeof R != "symbol" &&
        typeof R != "boolean" &&
        (t.name = R),
      Cs(t);
  }
  function cl(t, s, a) {
    (s === "number" && an(t.ownerDocument) === t) ||
      t.defaultValue === "" + a ||
      (t.defaultValue = "" + a);
  }
  function An(t, s, a, o) {
    if (((t = t.options), s)) {
      s = {};
      for (var m = 0; m < a.length; m++) s["$" + a[m]] = !0;
      for (a = 0; a < t.length; a++)
        (m = s.hasOwnProperty("$" + t[a].value)),
          t[a].selected !== m && (t[a].selected = m),
          m && o && (t[a].defaultSelected = !0);
    } else {
      for (a = "" + je(a), s = null, m = 0; m < t.length; m++) {
        if (t[m].value === a) {
          (t[m].selected = !0), o && (t[m].defaultSelected = !0);
          return;
        }
        s !== null || t[m].disabled || (s = t[m]);
      }
      s !== null && (s.selected = !0);
    }
  }
  function tl(t, s, a) {
    if (s != null && ((s = "" + je(s)), s !== t.value && (t.value = s), a == null)) {
      t.defaultValue !== s && (t.defaultValue = s);
      return;
    }
    t.defaultValue = a != null ? "" + je(a) : "";
  }
  function gi(t, s, a, o) {
    if (s == null) {
      if (o != null) {
        if (a != null) throw Error(c(92));
        if (de(o)) {
          if (1 < o.length) throw Error(c(93));
          o = o[0];
        }
        a = o;
      }
      a == null && (a = ""), (s = a);
    }
    (a = je(s)),
      (t.defaultValue = a),
      (o = t.textContent),
      o === a && o !== "" && o !== null && (t.value = o),
      Cs(t);
  }
  function Fs(t, s) {
    if (s) {
      var a = t.firstChild;
      if (a && a === t.lastChild && a.nodeType === 3) {
        a.nodeValue = s;
        return;
      }
    }
    t.textContent = s;
  }
  var Xl = new Set(
    "animationIterationCount aspectRatio borderImageOutset borderImageSlice borderImageWidth boxFlex boxFlexGroup boxOrdinalGroup columnCount columns flex flexGrow flexPositive flexShrink flexNegative flexOrder gridArea gridRow gridRowEnd gridRowSpan gridRowStart gridColumn gridColumnEnd gridColumnSpan gridColumnStart fontWeight lineClamp lineHeight opacity order orphans scale tabSize widows zIndex zoom fillOpacity floodOpacity stopOpacity strokeDasharray strokeDashoffset strokeMiterlimit strokeOpacity strokeWidth MozAnimationIterationCount MozBoxFlex MozBoxFlexGroup MozLineClamp msAnimationIterationCount msFlex msZoom msFlexGrow msFlexNegative msFlexOrder msFlexPositive msFlexShrink msGridColumn msGridColumnSpan msGridRow msGridRowSpan WebkitAnimationIterationCount WebkitBoxFlex WebKitBoxFlexGroup WebkitBoxOrdinalGroup WebkitColumnCount WebkitColumns WebkitFlex WebkitFlexGrow WebkitFlexPositive WebkitFlexShrink WebkitLineClamp".split(
      " ",
    ),
  );
  function ke(t, s, a) {
    var o = s.indexOf("--") === 0;
    a == null || typeof a == "boolean" || a === ""
      ? o
        ? t.setProperty(s, "")
        : s === "float"
          ? (t.cssFloat = "")
          : (t[s] = "")
      : o
        ? t.setProperty(s, a)
        : typeof a != "number" || a === 0 || Xl.has(s)
          ? s === "float"
            ? (t.cssFloat = a)
            : (t[s] = ("" + a).trim())
          : (t[s] = a + "px");
  }
  function rt(t, s, a) {
    if (s != null && typeof s != "object") throw Error(c(62));
    if (((t = t.style), a != null)) {
      for (var o in a)
        !a.hasOwnProperty(o) ||
          (s != null && s.hasOwnProperty(o)) ||
          (o.indexOf("--") === 0
            ? t.setProperty(o, "")
            : o === "float"
              ? (t.cssFloat = "")
              : (t[o] = ""));
      for (var m in s) (o = s[m]), s.hasOwnProperty(m) && a[m] !== o && ke(t, m, o);
    } else for (var f in s) s.hasOwnProperty(f) && ke(t, f, s[f]);
  }
  function Pt(t) {
    if (t.indexOf("-") === -1) return !1;
    switch (t) {
      case "annotation-xml":
      case "color-profile":
      case "font-face":
      case "font-face-src":
      case "font-face-uri":
      case "font-face-format":
      case "font-face-name":
      case "missing-glyph":
        return !1;
      default:
        return !0;
    }
  }
  var sl = new Map([
      ["acceptCharset", "accept-charset"],
      ["htmlFor", "for"],
      ["httpEquiv", "http-equiv"],
      ["crossOrigin", "crossorigin"],
      ["accentHeight", "accent-height"],
      ["alignmentBaseline", "alignment-baseline"],
      ["arabicForm", "arabic-form"],
      ["baselineShift", "baseline-shift"],
      ["capHeight", "cap-height"],
      ["clipPath", "clip-path"],
      ["clipRule", "clip-rule"],
      ["colorInterpolation", "color-interpolation"],
      ["colorInterpolationFilters", "color-interpolation-filters"],
      ["colorProfile", "color-profile"],
      ["colorRendering", "color-rendering"],
      ["dominantBaseline", "dominant-baseline"],
      ["enableBackground", "enable-background"],
      ["fillOpacity", "fill-opacity"],
      ["fillRule", "fill-rule"],
      ["floodColor", "flood-color"],
      ["floodOpacity", "flood-opacity"],
      ["fontFamily", "font-family"],
      ["fontSize", "font-size"],
      ["fontSizeAdjust", "font-size-adjust"],
      ["fontStretch", "font-stretch"],
      ["fontStyle", "font-style"],
      ["fontVariant", "font-variant"],
      ["fontWeight", "font-weight"],
      ["glyphName", "glyph-name"],
      ["glyphOrientationHorizontal", "glyph-orientation-horizontal"],
      ["glyphOrientationVertical", "glyph-orientation-vertical"],
      ["horizAdvX", "horiz-adv-x"],
      ["horizOriginX", "horiz-origin-x"],
      ["imageRendering", "image-rendering"],
      ["letterSpacing", "letter-spacing"],
      ["lightingColor", "lighting-color"],
      ["markerEnd", "marker-end"],
      ["markerMid", "marker-mid"],
      ["markerStart", "marker-start"],
      ["overlinePosition", "overline-position"],
      ["overlineThickness", "overline-thickness"],
      ["paintOrder", "paint-order"],
      ["panose-1", "panose-1"],
      ["pointerEvents", "pointer-events"],
      ["renderingIntent", "rendering-intent"],
      ["shapeRendering", "shape-rendering"],
      ["stopColor", "stop-color"],
      ["stopOpacity", "stop-opacity"],
      ["strikethroughPosition", "strikethrough-position"],
      ["strikethroughThickness", "strikethrough-thickness"],
      ["strokeDasharray", "stroke-dasharray"],
      ["strokeDashoffset", "stroke-dashoffset"],
      ["strokeLinecap", "stroke-linecap"],
      ["strokeLinejoin", "stroke-linejoin"],
      ["strokeMiterlimit", "stroke-miterlimit"],
      ["strokeOpacity", "stroke-opacity"],
      ["strokeWidth", "stroke-width"],
      ["textAnchor", "text-anchor"],
      ["textDecoration", "text-decoration"],
      ["textRendering", "text-rendering"],
      ["transformOrigin", "transform-origin"],
      ["underlinePosition", "underline-position"],
      ["underlineThickness", "underline-thickness"],
      ["unicodeBidi", "unicode-bidi"],
      ["unicodeRange", "unicode-range"],
      ["unitsPerEm", "units-per-em"],
      ["vAlphabetic", "v-alphabetic"],
      ["vHanging", "v-hanging"],
      ["vIdeographic", "v-ideographic"],
      ["vMathematical", "v-mathematical"],
      ["vectorEffect", "vector-effect"],
      ["vertAdvY", "vert-adv-y"],
      ["vertOriginX", "vert-origin-x"],
      ["vertOriginY", "vert-origin-y"],
      ["wordSpacing", "word-spacing"],
      ["writingMode", "writing-mode"],
      ["xmlnsXlink", "xmlns:xlink"],
      ["xHeight", "x-height"],
    ]),
    Bl =
      /^[\u0000-\u001F ]*j[\r\n\t]*a[\r\n\t]*v[\r\n\t]*a[\r\n\t]*s[\r\n\t]*c[\r\n\t]*r[\r\n\t]*i[\r\n\t]*p[\r\n\t]*t[\r\n\t]*:/i;
  function Cn(t) {
    return Bl.test("" + t)
      ? "javascript:throw new Error('React has blocked a javascript: URL as a security precaution.')"
      : t;
  }
  function Us() {}
  var Ln = null;
  function Dn(t) {
    return (
      (t = t.target || t.srcElement || window),
      t.correspondingUseElement && (t = t.correspondingUseElement),
      t.nodeType === 3 ? t.parentNode : t
    );
  }
  var Sn = null,
    Jn = null;
  function Ol(t) {
    var s = Ue(t);
    if (s && (t = s.stateNode)) {
      var a = t[es] || null;
      e: switch (((t = s.stateNode), s.type)) {
        case "input":
          if (
            (ps(
              t,
              a.value,
              a.defaultValue,
              a.defaultValue,
              a.checked,
              a.defaultChecked,
              a.type,
              a.name,
            ),
            (s = a.name),
            a.type === "radio" && s != null)
          ) {
            for (a = t; a.parentNode; ) a = a.parentNode;
            for (
              a = a.querySelectorAll('input[name="' + Hs("" + s) + '"][type="radio"]'), s = 0;
              s < a.length;
              s++
            ) {
              var o = a[s];
              if (o !== t && o.form === t.form) {
                var m = o[es] || null;
                if (!m) throw Error(c(90));
                ps(
                  o,
                  m.value,
                  m.defaultValue,
                  m.defaultValue,
                  m.checked,
                  m.defaultChecked,
                  m.type,
                  m.name,
                );
              }
            }
            for (s = 0; s < a.length; s++) (o = a[s]), o.form === t.form && js(o);
          }
          break e;
        case "textarea":
          tl(t, a.value, a.defaultValue);
          break e;
        case "select":
          (s = a.value), s != null && An(t, !!a.multiple, s, !1);
      }
    }
  }
  var rn = !1;
  function xl(t, s, a) {
    if (rn) return t(s, a);
    rn = !0;
    try {
      var o = t(s);
      return o;
    } finally {
      if (
        ((rn = !1),
        (Sn !== null || Jn !== null) &&
          (hh(), Sn && ((s = Sn), (t = Jn), (Jn = Sn = null), Ol(s), t)))
      )
        for (s = 0; s < t.length; s++) Ol(t[s]);
    }
  }
  function Js(t, s) {
    var a = t.stateNode;
    if (a === null) return null;
    var o = a[es] || null;
    if (o === null) return null;
    a = o[s];
    e: switch (s) {
      case "onClick":
      case "onClickCapture":
      case "onDoubleClick":
      case "onDoubleClickCapture":
      case "onMouseDown":
      case "onMouseDownCapture":
      case "onMouseMove":
      case "onMouseMoveCapture":
      case "onMouseUp":
      case "onMouseUpCapture":
      case "onMouseEnter":
        (o = !o.disabled) ||
          ((t = t.type),
          (o = !(t === "button" || t === "input" || t === "select" || t === "textarea"))),
          (t = !o);
        break e;
      default:
        t = !1;
    }
    if (t) return null;
    if (a && typeof a != "function") throw Error(c(231, s, typeof a));
    return a;
  }
  var Zn = !(
      typeof window > "u" ||
      typeof window.document > "u" ||
      typeof window.document.createElement > "u"
    ),
    Zs = !1;
  if (Zn)
    try {
      var us = {};
      Object.defineProperty(us, "passive", {
        get: function () {
          Zs = !0;
        },
      }),
        window.addEventListener("test", us, us),
        window.removeEventListener("test", us, us);
    } catch {
      Zs = !1;
    }
  var cn = null,
    Un = null,
    qs = null;
  function Xt() {
    if (qs) return qs;
    var t,
      s = Un,
      a = s.length,
      o,
      m = "value" in cn ? cn.value : cn.textContent,
      f = m.length;
    for (t = 0; t < a && s[t] === m[t]; t++);
    var R = a - t;
    for (o = 1; o <= R && s[a - o] === m[f - o]; o++);
    return (qs = m.slice(t, 1 < o ? 1 - o : void 0));
  }
  function Xs(t) {
    var s = t.keyCode;
    return (
      "charCode" in t ? ((t = t.charCode), t === 0 && s === 13 && (t = 13)) : (t = s),
      t === 10 && (t = 13),
      32 <= t || t === 13 ? t : 0
    );
  }
  function Sl() {
    return !0;
  }
  function Hn() {
    return !1;
  }
  function Qs(t) {
    function s(a, o, m, f, R) {
      (this._reactName = a),
        (this._targetInst = m),
        (this.type = o),
        (this.nativeEvent = f),
        (this.target = R),
        (this.currentTarget = null);
      for (var V in t) t.hasOwnProperty(V) && ((a = t[V]), (this[V] = a ? a(f) : f[V]));
      return (
        (this.isDefaultPrevented = (
          f.defaultPrevented != null
            ? f.defaultPrevented
            : f.returnValue === !1
        )
          ? Sl
          : Hn),
        (this.isPropagationStopped = Hn),
        this
      );
    }
    return (
      g(s.prototype, {
        preventDefault: function () {
          this.defaultPrevented = !0;
          var a = this.nativeEvent;
          a &&
            (a.preventDefault
              ? a.preventDefault()
              : typeof a.returnValue != "unknown" && (a.returnValue = !1),
            (this.isDefaultPrevented = Sl));
        },
        stopPropagation: function () {
          var a = this.nativeEvent;
          a &&
            (a.stopPropagation
              ? a.stopPropagation()
              : typeof a.cancelBubble != "unknown" && (a.cancelBubble = !0),
            (this.isPropagationStopped = Sl));
        },
        persist: function () {},
        isPersistent: Sl,
      }),
      s
    );
  }
  var Gn = {
      eventPhase: 0,
      bubbles: 0,
      cancelable: 0,
      timeStamp: function (t) {
        return t.timeStamp || Date.now();
      },
      defaultPrevented: 0,
      isTrusted: 0,
    },
    jl = Qs(Gn),
    kl = g({}, Gn, { view: 0, detail: 0 }),
    $l = Qs(kl),
    Nl,
    $,
    Ye,
    yt = g({}, kl, {
      screenX: 0,
      screenY: 0,
      clientX: 0,
      clientY: 0,
      pageX: 0,
      pageY: 0,
      ctrlKey: 0,
      shiftKey: 0,
      altKey: 0,
      metaKey: 0,
      getModifierState: ri,
      button: 0,
      buttons: 0,
      relatedTarget: function (t) {
        return t.relatedTarget === void 0
          ? t.fromElement === t.srcElement
            ? t.toElement
            : t.fromElement
          : t.relatedTarget;
      },
      movementX: function (t) {
        return "movementX" in t
          ? t.movementX
          : (t !== Ye &&
              (Ye && t.type === "mousemove"
                ? ((Nl = t.screenX - Ye.screenX), ($ = t.screenY - Ye.screenY))
                : ($ = Nl = 0),
              (Ye = t)),
            Nl);
      },
      movementY: function (t) {
        return "movementY" in t ? t.movementY : $;
      },
    }),
    Ss = Qs(yt),
    ks = g({}, yt, { dataTransfer: 0 }),
    ol = Qs(ks),
    wl = g({}, kl, { relatedTarget: 0 }),
    Vt = Qs(wl),
    Ml = g({}, Gn, { animationName: 0, elapsedTime: 0, pseudoElement: 0 }),
    Al = Qs(Ml),
    gl = g({}, Gn, {
      clipboardData: function (t) {
        return "clipboardData" in t ? t.clipboardData : window.clipboardData;
      },
    }),
    nl = Qs(gl),
    _l = g({}, Gn, { data: 0 }),
    Dl = Qs(_l),
    fi = {
      Esc: "Escape",
      Spacebar: " ",
      Left: "ArrowLeft",
      Up: "ArrowUp",
      Right: "ArrowRight",
      Down: "ArrowDown",
      Del: "Delete",
      Win: "OS",
      Menu: "ContextMenu",
      Apps: "ContextMenu",
      Scroll: "ScrollLock",
      MozPrintableKey: "Unidentified",
    },
    qn = {
      8: "Backspace",
      9: "Tab",
      12: "Clear",
      13: "Enter",
      16: "Shift",
      17: "Control",
      18: "Alt",
      19: "Pause",
      20: "CapsLock",
      27: "Escape",
      32: " ",
      33: "PageUp",
      34: "PageDown",
      35: "End",
      36: "Home",
      37: "ArrowLeft",
      38: "ArrowUp",
      39: "ArrowRight",
      40: "ArrowDown",
      45: "Insert",
      46: "Delete",
      112: "F1",
      113: "F2",
      114: "F3",
      115: "F4",
      116: "F5",
      117: "F6",
      118: "F7",
      119: "F8",
      120: "F9",
      121: "F10",
      122: "F11",
      123: "F12",
      144: "NumLock",
      145: "ScrollLock",
      224: "Meta",
    },
    pl = { Alt: "altKey", Control: "ctrlKey", Meta: "metaKey", Shift: "shiftKey" };
  function ai(t) {
    var s = this.nativeEvent;
    return s.getModifierState ? s.getModifierState(t) : (t = pl[t]) ? !!s[t] : !1;
  }
  function ri() {
    return ai;
  }
  var Tl = g({}, kl, {
      key: function (t) {
        if (t.key) {
          var s = fi[t.key] || t.key;
          if (s !== "Unidentified") return s;
        }
        return t.type === "keypress"
          ? ((t = Xs(t)), t === 13 ? "Enter" : String.fromCharCode(t))
          : t.type === "keydown" || t.type === "keyup"
            ? qn[t.keyCode] || "Unidentified"
            : "";
      },
      code: 0,
      location: 0,
      ctrlKey: 0,
      shiftKey: 0,
      altKey: 0,
      metaKey: 0,
      repeat: 0,
      locale: 0,
      getModifierState: ri,
      charCode: function (t) {
        return t.type === "keypress" ? Xs(t) : 0;
      },
      keyCode: function (t) {
        return t.type === "keydown" || t.type === "keyup" ? t.keyCode : 0;
      },
      which: function (t) {
        return t.type === "keypress"
          ? Xs(t)
          : t.type === "keydown" || t.type === "keyup"
            ? t.keyCode
            : 0;
      },
    }),
    En = Qs(Tl),
    ml = g({}, yt, {
      pointerId: 0,
      width: 0,
      height: 0,
      pressure: 0,
      tangentialPressure: 0,
      tiltX: 0,
      tiltY: 0,
      twist: 0,
      pointerType: 0,
      isPrimary: 0,
    }),
    G = Qs(ml),
    _e = g({}, kl, {
      touches: 0,
      targetTouches: 0,
      changedTouches: 0,
      altKey: 0,
      metaKey: 0,
      ctrlKey: 0,
      shiftKey: 0,
      getModifierState: ri,
    }),
    xt = Qs(_e),
    Tt = g({}, Gn, { propertyName: 0, elapsedTime: 0, pseudoElement: 0 }),
    Qn = Qs(Tt),
    Xn = g({}, yt, {
      deltaX: function (t) {
        return "deltaX" in t ? t.deltaX : "wheelDeltaX" in t ? -t.wheelDeltaX : 0;
      },
      deltaY: function (t) {
        return "deltaY" in t
          ? t.deltaY
          : "wheelDeltaY" in t
            ? -t.wheelDeltaY
            : "wheelDelta" in t
              ? -t.wheelDelta
              : 0;
      },
      deltaZ: 0,
      deltaMode: 0,
    }),
    yi = Qs(Xn),
    os = g({}, Gn, { newState: 0, oldState: 0 }),
    fl = Qs(os),
    ls = [9, 13, 27, 32],
    vn = Zn && "CompositionEvent" in window,
    Ll = null;
  Zn && "documentMode" in document && (Ll = document.documentMode);
  var Pa = Zn && "TextEvent" in window && !Ll,
    la = Zn && (!vn || (Ll && 8 < Ll && 11 >= Ll)),
    ia = " ",
    ka = !1;
  function Na(t, s) {
    switch (t) {
      case "keyup":
        return ls.indexOf(s.keyCode) !== -1;
      case "keydown":
        return s.keyCode !== 229;
      case "keypress":
      case "mousedown":
      case "focusout":
        return !0;
      default:
        return !1;
    }
  }
  function Qi(t) {
    return ((t = t.detail), typeof t == "object" && "data" in t ? t.data : null);
  }
  var K = !1;
  function Ae(t, s) {
    switch (t) {
      case "compositionend":
        return Qi(s);
      case "keypress":
        return s.which !== 32 ? null : ((ka = !0), ia);
      case "textInput":
        return ((t = s.data), t === ia && ka ? null : t);
      default:
        return null;
    }
  }
  function vt(t, s) {
    if (K)
      return t === "compositionend" || (!vn && Na(t, s))
        ? ((t = Xt()), (qs = Un = cn = null), (K = !1), t)
        : null;
    switch (t) {
      case "paste":
        return null;
      case "keypress":
        if (!(s.ctrlKey || s.altKey || s.metaKey) || (s.ctrlKey && s.altKey)) {
          if (s.char && 1 < s.char.length) return s.char;
          if (s.which) return String.fromCharCode(s.which);
        }
        return null;
      case "compositionend":
        return la && s.locale !== "ko" ? null : s.data;
      default:
        return null;
    }
  }
  var is = {
    color: !0,
    date: !0,
    datetime: !0,
    "datetime-local": !0,
    email: !0,
    month: !0,
    number: !0,
    password: !0,
    range: !0,
    search: !0,
    tel: !0,
    text: !0,
    time: !0,
    url: !0,
    week: !0,
  };
  function aa(t) {
    var s = t && t.nodeName && t.nodeName.toLowerCase();
    return s === "input" ? !!is[t.type] : s === "textarea";
  }
  function Di(t, s, a, o) {
    Sn ? (Jn ? Jn.push(o) : (Jn = [o])) : (Sn = o),
      (s = fh(s, "onChange")),
      0 < s.length &&
        ((a = new jl("onChange", "change", null, a, o)), t.push({ event: a, listeners: s }));
  }
  var ki = null,
    Vi = null;
  function ur(t) {
    Xg(t, 0);
  }
  function ra(t) {
    var s = ht(t);
    if (js(s)) return t;
  }
  function Ki(t, s) {
    if (t === "change") return s;
  }
  var te = !1;
  if (Zn) {
    var Ct;
    if (Zn) {
      var yl = "oninput" in document;
      if (!yl) {
        var ae = document.createElement("div");
        ae.setAttribute("oninput", "return;"), (yl = typeof ae.oninput == "function");
      }
      Ct = yl;
    } else Ct = !1;
    te = Ct && (!document.documentMode || 9 < document.documentMode);
  }
  function Nt() {
    ki && (ki.detachEvent("onpropertychange", qt), (Vi = ki = null));
  }
  function qt(t) {
    if (t.propertyName === "value" && ra(Vi)) {
      var s = [];
      Di(s, Vi, t, Dn(t)), xl(ur, s);
    }
  }
  function $s(t, s, a) {
    t === "focusin"
      ? (Nt(), (ki = s), (Vi = a), ki.attachEvent("onpropertychange", qt))
      : t === "focusout" && Nt();
  }
  function on(t) {
    if (t === "selectionchange" || t === "keyup" || t === "keydown") return ra(Vi);
  }
  function hr(t, s) {
    if (t === "click") return ra(s);
  }
  function Nd(t, s) {
    if (t === "input" || t === "change") return ra(s);
  }
  function Jc(t, s) {
    return (t === s && (t !== 0 || 1 / t === 1 / s)) || (t !== t && s !== s);
  }
  var Ti = typeof Object.is == "function" ? Object.is : Jc;
  function Va(t, s) {
    if (Ti(t, s)) return !0;
    if (typeof t != "object" || t === null || typeof s != "object" || s === null) return !1;
    var a = Object.keys(t),
      o = Object.keys(s);
    if (a.length !== o.length) return !1;
    for (o = 0; o < a.length; o++) {
      var m = a[o];
      if (!Ee.call(s, m) || !Ti(t[m], s[m])) return !1;
    }
    return !0;
  }
  function To(t) {
    for (; t && t.firstChild; ) t = t.firstChild;
    return t;
  }
  function qc(t, s) {
    var a = To(t);
    t = 0;
    for (var o; a; ) {
      if (a.nodeType === 3) {
        if (((o = t + a.textContent.length), t <= s && o >= s)) return { node: a, offset: s - t };
        t = o;
      }
      e: {
        for (; a; ) {
          if (a.nextSibling) {
            a = a.nextSibling;
            break e;
          }
          a = a.parentNode;
        }
        a = void 0;
      }
      a = To(a);
    }
  }
  function zo(t, s) {
    return t && s
      ? t === s
        ? !0
        : t && t.nodeType === 3
          ? !1
          : s && s.nodeType === 3
            ? zo(t, s.parentNode)
            : "contains" in t
              ? t.contains(s)
              : t.compareDocumentPosition
                ? !!(t.compareDocumentPosition(s) & 16)
                : !1
      : !1;
  }
  function uc(t) {
    t =
      t != null && t.ownerDocument != null && t.ownerDocument.defaultView != null
        ? t.ownerDocument.defaultView
        : window;
    for (var s = an(t.document); s instanceof t.HTMLIFrameElement; ) {
      try {
        var a = typeof s.contentWindow.location.href == "string";
      } catch {
        a = !1;
      }
      if (a) t = s.contentWindow;
      else break;
      s = an(t.document);
    }
    return s;
  }
  function Xc(t) {
    var s = t && t.nodeName && t.nodeName.toLowerCase();
    return (
      s &&
      ((s === "input" &&
        (t.type === "text" ||
          t.type === "search" ||
          t.type === "tel" ||
          t.type === "url" ||
          t.type === "password")) ||
        s === "textarea" ||
        t.contentEditable === "true")
    );
  }
  var $c = Zn && "documentMode" in document && 11 >= document.documentMode,
    xr = null,
    jr = null,
    Pr = null,
    Br = !1;
  function Ba(t, s, a) {
    var o = a.window === a ? a.document : a.nodeType === 9 ? a : a.ownerDocument;
    Br ||
      xr == null ||
      xr !== an(o) ||
      ((o = xr),
      "selectionStart" in o && Xc(o)
        ? (o = { start: o.selectionStart, end: o.selectionEnd })
        : ((o = ((o.ownerDocument && o.ownerDocument.defaultView) || window).getSelection()),
          (o = {
            anchorNode: o.anchorNode,
            anchorOffset: o.anchorOffset,
            focusNode: o.focusNode,
            focusOffset: o.focusOffset,
          })),
      (Pr && Va(Pr, o)) ||
        ((Pr = o),
        (o = fh(jr, "onSelect")),
        0 < o.length &&
          ((s = new jl("onSelect", "select", null, s, a)),
          t.push({ event: s, listeners: o }),
          (s.target = xr))));
  }
  function wa(t, s) {
    var a = {};
    return (
      (a[t.toLowerCase()] = s.toLowerCase()),
      (a["Webkit" + t] = "webkit" + s),
      (a["Moz" + t] = "moz" + s),
      a
    );
  }
  var pr = {
      animationend: wa("Animation", "AnimationEnd"),
      animationiteration: wa("Animation", "AnimationIteration"),
      animationstart: wa("Animation", "AnimationStart"),
      transitionrun: wa("Transition", "TransitionRun"),
      transitionstart: wa("Transition", "TransitionStart"),
      transitioncancel: wa("Transition", "TransitionCancel"),
      transitionend: wa("Transition", "TransitionEnd"),
    },
    hc = {},
    _c = {};
  Zn &&
    ((_c = document.createElement("div").style),
    "AnimationEvent" in window ||
      (delete pr.animationend.animation,
      delete pr.animationiteration.animation,
      delete pr.animationstart.animation),
    "TransitionEvent" in window || delete pr.transitionend.transition);
  function Oa(t) {
    if (hc[t]) return hc[t];
    if (!pr[t]) return t;
    var s = pr[t],
      a;
    for (a in s) if (s.hasOwnProperty(a) && a in _c) return (hc[t] = s[a]);
    return t;
  }
  var Ro = Oa("animationend"),
    Ka = Oa("animationiteration"),
    eo = Oa("animationstart"),
    Zo = Oa("transitionrun"),
    ll = Oa("transitionstart"),
    to = Oa("transitioncancel"),
    ca = Oa("transitionend"),
    Or = new Map(),
    Lr =
      "abort auxClick beforeToggle cancel canPlay canPlayThrough click close contextMenu copy cut drag dragEnd dragEnter dragExit dragLeave dragOver dragStart drop durationChange emptied encrypted ended error gotPointerCapture input invalid keyDown keyPress keyUp load loadedData loadedMetadata loadStart lostPointerCapture mouseDown mouseMove mouseOut mouseOver mouseUp paste pause play playing pointerCancel pointerDown pointerMove pointerOut pointerOver pointerUp progress rateChange reset resize seeked seeking stalled submit suspend timeUpdate touchCancel touchEnd touchStart volumeChange scroll toggle touchMove waiting wheel".split(
        " ",
      );
  Lr.push("scrollEnd");
  function _(t, s) {
    Or.set(t, s), _s(s, [t]);
  }
  var wt =
      typeof reportError == "function"
        ? reportError
        : function (t) {
            if (typeof window == "object" && typeof window.ErrorEvent == "function") {
              var s = new window.ErrorEvent("error", {
                bubbles: !0,
                cancelable: !0,
                message:
                  typeof t == "object" && t !== null && typeof t.message == "string"
                    ? String(t.message)
                    : String(t),
                error: t,
              });
              if (!window.dispatchEvent(s)) return;
            } else if (typeof process == "object" && typeof process.emit == "function") {
              process.emit("uncaughtException", t);
              return;
            }
            console.error(t);
          },
    ds = [],
    zi = 0,
    Li = 0;
  function La() {
    for (var t = zi, s = (Li = zi = 0); s < t; ) {
      var a = ds[s];
      ds[s++] = null;
      var o = ds[s];
      ds[s++] = null;
      var m = ds[s];
      ds[s++] = null;
      var f = ds[s];
      if (((ds[s++] = null), o !== null && m !== null)) {
        var R = o.pending;
        R === null ? (m.next = m) : ((m.next = R.next), (R.next = m)), (o.pending = m);
      }
      f !== 0 && Eo(a, m, f);
    }
  }
  function so(t, s, a, o) {
    (ds[zi++] = t),
      (ds[zi++] = s),
      (ds[zi++] = a),
      (ds[zi++] = o),
      (Li |= o),
      (t.lanes |= o),
      (t = t.alternate),
      t !== null && (t.lanes |= o);
  }
  function Ja(t, s, a, o) {
    return (so(t, s, a, o), no(t));
  }
  function mr(t, s) {
    return (so(t, null, null, s), no(t));
  }
  function Eo(t, s, a) {
    t.lanes |= a;
    var o = t.alternate;
    o !== null && (o.lanes |= a);
    for (var m = !1, f = t.return; f !== null; )
      (f.childLanes |= a),
        (o = f.alternate),
        o !== null && (o.childLanes |= a),
        f.tag === 22 && ((t = f.stateNode), t === null || t._visibility & 1 || (m = !0)),
        (t = f),
        (f = f.return);
    return t.tag === 3
      ? ((f = t.stateNode),
        m &&
          s !== null &&
          ((m = 31 - pt(a)),
          (t = f.hiddenUpdates),
          (o = t[m]),
          o === null ? (t[m] = [s]) : o.push(s),
          (s.lane = a | 536870912)),
        f)
      : null;
  }
  function no(t) {
    if (50 < $d) throw (($d = 0), (yj = null), Error(c(185)));
    for (var s = t.return; s !== null; ) (t = s), (s = t.return);
    return t.tag === 3 ? t.stateNode : null;
  }
  var xc = {};
  function oa(t, s, a, o) {
    (this.tag = t),
      (this.key = a),
      (this.sibling =
        this.child =
        this.return =
        this.stateNode =
        this.type =
        this.elementType =
          null),
      (this.index = 0),
      (this.refCleanup = this.ref = null),
      (this.pendingProps = s),
      (this.dependencies = this.memoizedState = this.updateQueue = this.memoizedProps = null),
      (this.mode = o),
      (this.subtreeFlags = this.flags = 0),
      (this.deletions = null),
      (this.childLanes = this.lanes = 0),
      (this.alternate = null);
  }
  function ms(t, s, a, o) {
    return new oa(t, s, a, o);
  }
  function Hr(t) {
    return ((t = t.prototype), !(!t || !t.isReactComponent));
  }
  function da(t, s) {
    var a = t.alternate;
    return (
      a === null
        ? ((a = ms(t.tag, s, t.key, t.mode)),
          (a.elementType = t.elementType),
          (a.type = t.type),
          (a.stateNode = t.stateNode),
          (a.alternate = t),
          (t.alternate = a))
        : ((a.pendingProps = s),
          (a.type = t.type),
          (a.flags = 0),
          (a.subtreeFlags = 0),
          (a.deletions = null)),
      (a.flags = t.flags & 65011712),
      (a.childLanes = t.childLanes),
      (a.lanes = t.lanes),
      (a.child = t.child),
      (a.memoizedProps = t.memoizedProps),
      (a.memoizedState = t.memoizedState),
      (a.updateQueue = t.updateQueue),
      (s = t.dependencies),
      (a.dependencies = s === null ? null : { lanes: s.lanes, firstContext: s.firstContext }),
      (a.sibling = t.sibling),
      (a.index = t.index),
      (a.ref = t.ref),
      (a.refCleanup = t.refCleanup),
      a
    );
  }
  function Po(t, s) {
    t.flags &= 65011714;
    var a = t.alternate;
    return (
      a === null
        ? ((t.childLanes = 0),
          (t.lanes = s),
          (t.child = null),
          (t.subtreeFlags = 0),
          (t.memoizedProps = null),
          (t.memoizedState = null),
          (t.updateQueue = null),
          (t.dependencies = null),
          (t.stateNode = null))
        : ((t.childLanes = a.childLanes),
          (t.lanes = a.lanes),
          (t.child = a.child),
          (t.subtreeFlags = 0),
          (t.deletions = null),
          (t.memoizedProps = a.memoizedProps),
          (t.memoizedState = a.memoizedState),
          (t.updateQueue = a.updateQueue),
          (t.type = a.type),
          (s = a.dependencies),
          (t.dependencies = s === null ? null : { lanes: s.lanes, firstContext: s.firstContext })),
      t
    );
  }
  function lo(t, s, a, o, m, f) {
    var R = 0;
    if (((o = t), typeof t == "function")) Hr(t) && (R = 1);
    else if (typeof t == "string")
      R = SS(t, a, E.current) ? 26 : t === "html" || t === "head" || t === "body" ? 27 : 5;
    else
      e: switch (t) {
        case q:
          return ((t = ms(31, a, s, m)), (t.elementType = q), (t.lanes = f), t);
        case A:
          return bs(a.children, m, f, s);
        case z:
          (R = 8), (m |= 24);
          break;
        case w:
          return ((t = ms(12, a, s, m | 2)), (t.elementType = w), (t.lanes = f), t);
        case Z:
          return ((t = ms(13, a, s, m)), (t.elementType = Z), (t.lanes = f), t);
        case H:
          return ((t = ms(19, a, s, m)), (t.elementType = H), (t.lanes = f), t);
        default:
          if (typeof t == "object" && t !== null)
            switch (t.$$typeof) {
              case T:
                R = 10;
                break e;
              case N:
                R = 9;
                break e;
              case D:
                R = 11;
                break e;
              case U:
                R = 14;
                break e;
              case W:
                (R = 16), (o = null);
                break e;
            }
          (R = 29), (a = Error(c(130, t === null ? "null" : typeof t, ""))), (o = null);
      }
    return ((s = ms(R, a, s, m)), (s.elementType = t), (s.type = o), (s.lanes = f), s);
  }
  function bs(t, s, a, o) {
    return ((t = ms(7, t, o, s)), (t.lanes = a), t);
  }
  function Gr(t, s, a) {
    return ((t = ms(6, t, null, s)), (t.lanes = a), t);
  }
  function dl(t) {
    var s = ms(18, null, null, 0);
    return ((s.stateNode = t), s);
  }
  function jc(t, s, a) {
    return (
      (s = ms(4, t.children !== null ? t.children : [], t.key, s)),
      (s.lanes = a),
      (s.stateNode = {
        containerInfo: t.containerInfo,
        pendingChildren: null,
        implementation: t.implementation,
      }),
      s
    );
  }
  var io = new WeakMap();
  function Ji(t, s) {
    if (typeof t == "object" && t !== null) {
      var a = io.get(t);
      return a !== void 0 ? a : ((s = { value: t, source: s, stack: He(s) }), io.set(t, s), s);
    }
    return { value: t, source: s, stack: He(s) };
  }
  var Yr = [],
    Wr = 0,
    qa = null,
    pc = 0,
    pn = [],
    ua = 0,
    br = null,
    Ma = 1,
    Aa = "";
  function Xa(t, s) {
    (Yr[Wr++] = pc), (Yr[Wr++] = qa), (qa = t), (pc = s);
  }
  function Pu(t, s, a) {
    (pn[ua++] = Ma), (pn[ua++] = Aa), (pn[ua++] = br), (br = t);
    var o = Ma;
    t = Aa;
    var m = 32 - pt(o) - 1;
    (o &= ~(1 << m)), (a += 1);
    var f = 32 - pt(s) + m;
    if (30 < f) {
      var R = m - (m % 5);
      (f = (o & ((1 << R) - 1)).toString(32)),
        (o >>= R),
        (m -= R),
        (Ma = (1 << (32 - pt(s) + m)) | (a << m) | o),
        (Aa = f + t);
    } else (Ma = (1 << f) | (a << m) | o), (Aa = t);
  }
  function wd(t) {
    t.return !== null && (Xa(t, 1), Pu(t, 1, 0));
  }
  function Md(t) {
    for (; t === qa; ) (qa = Yr[--Wr]), (Yr[Wr] = null), (pc = Yr[--Wr]), (Yr[Wr] = null);
    for (; t === br; )
      (br = pn[--ua]),
        (pn[ua] = null),
        (Aa = pn[--ua]),
        (pn[ua] = null),
        (Ma = pn[--ua]),
        (pn[ua] = null);
  }
  function Bu(t, s) {
    (pn[ua++] = Ma), (pn[ua++] = Aa), (pn[ua++] = br), (Ma = s.id), (Aa = s.overflow), (br = t);
  }
  var vi = null,
    ul = null,
    dn = !1,
    gr = null,
    qi = !1,
    Ad = Error(c(519));
  function fr(t) {
    var s = Error(
      c(418, 1 < arguments.length && arguments[1] !== void 0 && arguments[1] ? "text" : "HTML", ""),
    );
    throw (bc(Ji(s, t)), Ad);
  }
  function Ou(t) {
    var s = t.stateNode,
      a = t.type,
      o = t.memoizedProps;
    switch (((s[_t] = t), (s[es] = o), a)) {
      case "dialog":
        hn("cancel", s), hn("close", s);
        break;
      case "iframe":
      case "object":
      case "embed":
        hn("load", s);
        break;
      case "video":
      case "audio":
        for (a = 0; a < eu.length; a++) hn(eu[a], s);
        break;
      case "source":
        hn("error", s);
        break;
      case "img":
      case "image":
      case "link":
        hn("error", s), hn("load", s);
        break;
      case "details":
        hn("toggle", s);
        break;
      case "input":
        hn("invalid", s),
          Rn(s, o.value, o.defaultValue, o.checked, o.defaultChecked, o.type, o.name, !0);
        break;
      case "select":
        hn("invalid", s);
        break;
      case "textarea":
        hn("invalid", s), gi(s, o.value, o.defaultValue, o.children);
    }
    (a = o.children),
      (typeof a != "string" && typeof a != "number" && typeof a != "bigint") ||
      s.textContent === "" + a ||
      o.suppressHydrationWarning === !0 ||
      tf(s.textContent, a)
        ? (o.popover != null && (hn("beforetoggle", s), hn("toggle", s)),
          o.onScroll != null && hn("scroll", s),
          o.onScrollEnd != null && hn("scrollend", s),
          o.onClick != null && (s.onclick = Us),
          (s = !0))
        : (s = !1),
      s || fr(t, !0);
  }
  function Lu(t) {
    for (vi = t.return; vi; )
      switch (vi.tag) {
        case 5:
        case 31:
        case 13:
          qi = !1;
          return;
        case 27:
        case 3:
          qi = !0;
          return;
        default:
          vi = vi.return;
      }
  }
  function mc(t) {
    if (t !== vi) return !1;
    if (!dn) return (Lu(t), (dn = !0), !1);
    var s = t.tag,
      a;
    if (
      ((a = s !== 3 && s !== 27) &&
        ((a = s === 5) &&
          ((a = t.type), (a = !(a !== "form" && a !== "button") || Ej(t.type, t.memoizedProps))),
        (a = !a)),
      a && ul && fr(t),
      Lu(t),
      s === 13)
    ) {
      if (((t = t.memoizedState), (t = t !== null ? t.dehydrated : null), !t)) throw Error(c(317));
      ul = uf(t);
    } else if (s === 31) {
      if (((t = t.memoizedState), (t = t !== null ? t.dehydrated : null), !t)) throw Error(c(317));
      ul = uf(t);
    } else
      s === 27
        ? ((s = ul), Dc(t.type) ? ((t = Hj), (Hj = null), (ul = t)) : (ul = s))
        : (ul = vi ? Ga(t.stateNode.nextSibling) : null);
    return !0;
  }
  function Fr() {
    (ul = vi = null), (dn = !1);
  }
  function Dd() {
    var t = gr;
    return (t !== null && (ma === null ? (ma = t) : ma.push.apply(ma, t), (gr = null)), t);
  }
  function bc(t) {
    gr === null ? (gr = [t]) : gr.push(t);
  }
  var Bo = O(null),
    Ur = null,
    $a = null;
  function yr(t, s, a) {
    ie(Bo, s._currentValue), (s._currentValue = a);
  }
  function _a(t) {
    (t._currentValue = Bo.current), ne(Bo);
  }
  function Td(t, s, a) {
    for (; t !== null; ) {
      var o = t.alternate;
      if (
        ((t.childLanes & s) !== s
          ? ((t.childLanes |= s), o !== null && (o.childLanes |= s))
          : o !== null && (o.childLanes & s) !== s && (o.childLanes |= s),
        t === a)
      )
        break;
      t = t.return;
    }
  }
  function zd(t, s, a, o) {
    var m = t.child;
    for (m !== null && (m.return = t); m !== null; ) {
      var f = m.dependencies;
      if (f !== null) {
        var R = m.child;
        f = f.firstContext;
        e: for (; f !== null; ) {
          var V = f;
          f = m;
          for (var ue = 0; ue < s.length; ue++)
            if (V.context === s[ue]) {
              (f.lanes |= a),
                (V = f.alternate),
                V !== null && (V.lanes |= a),
                Td(f.return, a, t),
                o || (R = null);
              break e;
            }
          f = V.next;
        }
      } else if (m.tag === 18) {
        if (((R = m.return), R === null)) throw Error(c(341));
        (R.lanes |= a), (f = R.alternate), f !== null && (f.lanes |= a), Td(R, a, t), (R = null);
      } else R = m.child;
      if (R !== null) R.return = m;
      else
        for (R = m; R !== null; ) {
          if (R === t) {
            R = null;
            break;
          }
          if (((m = R.sibling), m !== null)) {
            (m.return = R.return), (R = m);
            break;
          }
          R = R.return;
        }
      m = R;
    }
  }
  function Qr(t, s, a, o) {
    t = null;
    for (var m = s, f = !1; m !== null; ) {
      if (!f) {
        if ((m.flags & 524288) !== 0) f = !0;
        else if ((m.flags & 262144) !== 0) break;
      }
      if (m.tag === 10) {
        var R = m.alternate;
        if (R === null) throw Error(c(387));
        if (((R = R.memoizedProps), R !== null)) {
          var V = m.type;
          Ti(m.pendingProps.value, R.value) || (t !== null ? t.push(V) : (t = [V]));
        }
      } else if (m === pe.current) {
        if (((R = m.alternate), R === null)) throw Error(c(387));
        R.memoizedState.memoizedState !== m.memoizedState.memoizedState &&
          (t !== null ? t.push(iu) : (t = [iu]));
      }
      m = m.return;
    }
    t !== null && zd(s, t, a, o), (s.flags |= 262144);
  }
  function ao(t) {
    for (t = t.firstContext; t !== null; ) {
      if (!Ti(t.context._currentValue, t.memoizedValue)) return !0;
      t = t.next;
    }
    return !1;
  }
  function vr(t) {
    (Ur = t), ($a = null), (t = t.dependencies), t !== null && (t.firstContext = null);
  }
  function P(t) {
    return Lt(Ur, t);
  }
  function Fe(t, s) {
    return (Ur === null && vr(t), Lt(t, s));
  }
  function Lt(t, s) {
    var a = s._currentValue;
    if (((s = { context: s, memoizedValue: a, next: null }), $a === null)) {
      if (t === null) throw Error(c(308));
      ($a = s), (t.dependencies = { lanes: 0, firstContext: s }), (t.flags |= 524288);
    } else $a = $a.next = s;
    return a;
  }
  var Yn =
      typeof AbortController < "u"
        ? AbortController
        : function () {
            var t = [],
              s = (this.signal = {
                aborted: !1,
                addEventListener: function (a, o) {
                  t.push(o);
                },
              });
            this.abort = function () {
              (s.aborted = !0),
                t.forEach(function (a) {
                  return a();
                });
            };
          },
    ha = l.unstable_scheduleCallback,
    Ir = l.unstable_NormalPriority,
    zl = {
      $$typeof: T,
      Consumer: null,
      Provider: null,
      _currentValue: null,
      _currentValue2: null,
      _threadCount: 0,
    };
  function Ix() {
    return { controller: new Yn(), data: new Map(), refCount: 0 };
  }
  function Rd(t) {
    t.refCount--,
      t.refCount === 0 &&
        ha(Ir, function () {
          t.controller.abort();
        });
  }
  var Zd = null,
    Cx = 0,
    Oo = 0,
    Lo = null;
  function C1(t, s) {
    if (Zd === null) {
      var a = (Zd = []);
      (Cx = 0),
        (Oo = Nj()),
        (Lo = {
          status: "pending",
          value: void 0,
          then: function (o) {
            a.push(o);
          },
        });
    }
    return (Cx++, s.then(Gm, Gm), s);
  }
  function Gm() {
    if (--Cx === 0 && Zd !== null) {
      Lo !== null && (Lo.status = "fulfilled");
      var t = Zd;
      (Zd = null), (Oo = 0), (Lo = null);
      for (var s = 0; s < t.length; s++) (0, t[s])();
    }
  }
  function S1(t, s) {
    var a = [],
      o = {
        status: "pending",
        value: null,
        reason: null,
        then: function (m) {
          a.push(m);
        },
      };
    return (
      t.then(
        function () {
          (o.status = "fulfilled"), (o.value = s);
          for (var m = 0; m < a.length; m++) (0, a[m])(s);
        },
        function (m) {
          for (o.status = "rejected", o.reason = m, m = 0; m < a.length; m++) (0, a[m])(void 0);
        },
      ),
      o
    );
  }
  var Ym = B.S;
  B.S = function (t, s) {
    (kg = ft()),
      typeof s == "object" && s !== null && typeof s.then == "function" && C1(t, s),
      Ym !== null && Ym(t, s);
  };
  var ro = O(null);
  function Sx() {
    var t = ro.current;
    return t !== null ? t : hl.pooledCache;
  }
  function Hu(t, s) {
    s === null ? ie(ro, ro.current) : ie(ro, s.pool);
  }
  function Wm() {
    var t = Sx();
    return t === null ? null : { parent: zl._currentValue, pool: t };
  }
  var Ho = Error(c(460)),
    kx = Error(c(474)),
    Gu = Error(c(542)),
    Yu = { then: function () {} };
  function Fm(t) {
    return ((t = t.status), t === "fulfilled" || t === "rejected");
  }
  function Um(t, s, a) {
    switch (
      ((a = t[a]), a === void 0 ? t.push(s) : a !== s && (s.then(Us, Us), (s = a)), s.status)
    ) {
      case "fulfilled":
        return s.value;
      case "rejected":
        throw ((t = s.reason), Vm(t), t);
      default:
        if (typeof s.status == "string") s.then(Us, Us);
        else {
          if (((t = hl), t !== null && 100 < t.shellSuspendCounter)) throw Error(c(482));
          (t = s),
            (t.status = "pending"),
            t.then(
              function (o) {
                if (s.status === "pending") {
                  var m = s;
                  (m.status = "fulfilled"), (m.value = o);
                }
              },
              function (o) {
                if (s.status === "pending") {
                  var m = s;
                  (m.status = "rejected"), (m.reason = o);
                }
              },
            );
        }
        switch (s.status) {
          case "fulfilled":
            return s.value;
          case "rejected":
            throw ((t = s.reason), Vm(t), t);
        }
        throw ((oo = s), Ho);
    }
  }
  function co(t) {
    try {
      var s = t._init;
      return s(t._payload);
    } catch (a) {
      throw a !== null && typeof a == "object" && typeof a.then == "function" ? ((oo = a), Ho) : a;
    }
  }
  var oo = null;
  function Qm() {
    if (oo === null) throw Error(c(459));
    var t = oo;
    return ((oo = null), t);
  }
  function Vm(t) {
    if (t === Ho || t === Gu) throw Error(c(483));
  }
  var Go = null,
    Ed = 0;
  function Wu(t) {
    var s = Ed;
    return ((Ed += 1), Go === null && (Go = []), Um(Go, t, s));
  }
  function Pd(t, s) {
    (s = s.props.ref), (t.ref = s !== void 0 ? s : null);
  }
  function Fu(t, s) {
    throw s.$$typeof === S
      ? Error(c(525))
      : ((t = Object.prototype.toString.call(s)),
        Error(
          c(
            31,
            t === "[object Object]" ? "object with keys {" + Object.keys(s).join(", ") + "}" : t,
          ),
        ));
  }
  function Km(t) {
    function s(fe, xe) {
      if (t) {
        var Ne = fe.deletions;
        Ne === null ? ((fe.deletions = [xe]), (fe.flags |= 16)) : Ne.push(xe);
      }
    }
    function a(fe, xe) {
      if (!t) return null;
      for (; xe !== null; ) s(fe, xe), (xe = xe.sibling);
      return null;
    }
    function o(fe) {
      for (var xe = new Map(); fe !== null; )
        fe.key !== null ? xe.set(fe.key, fe) : xe.set(fe.index, fe), (fe = fe.sibling);
      return xe;
    }
    function m(fe, xe) {
      return ((fe = da(fe, xe)), (fe.index = 0), (fe.sibling = null), fe);
    }
    function f(fe, xe, Ne) {
      return (
        (fe.index = Ne),
        t
          ? ((Ne = fe.alternate),
            Ne !== null
              ? ((Ne = Ne.index), Ne < xe ? ((fe.flags |= 67108866), xe) : Ne)
              : ((fe.flags |= 67108866), xe))
          : ((fe.flags |= 1048576), xe)
      );
    }
    function R(fe) {
      return (t && fe.alternate === null && (fe.flags |= 67108866), fe);
    }
    function V(fe, xe, Ne, qe) {
      return xe === null || xe.tag !== 6
        ? ((xe = Gr(Ne, fe.mode, qe)), (xe.return = fe), xe)
        : ((xe = m(xe, Ne)), (xe.return = fe), xe);
    }
    function ue(fe, xe, Ne, qe) {
      var Kt = Ne.type;
      return Kt === A
        ? Ve(fe, xe, Ne.props.children, qe, Ne.key)
        : xe !== null &&
            (xe.elementType === Kt ||
              (typeof Kt == "object" && Kt !== null && Kt.$$typeof === W && co(Kt) === xe.type))
          ? ((xe = m(xe, Ne.props)), Pd(xe, Ne), (xe.return = fe), xe)
          : ((xe = lo(Ne.type, Ne.key, Ne.props, null, fe.mode, qe)),
            Pd(xe, Ne),
            (xe.return = fe),
            xe);
    }
    function we(fe, xe, Ne, qe) {
      return xe === null ||
        xe.tag !== 4 ||
        xe.stateNode.containerInfo !== Ne.containerInfo ||
        xe.stateNode.implementation !== Ne.implementation
        ? ((xe = jc(Ne, fe.mode, qe)), (xe.return = fe), xe)
        : ((xe = m(xe, Ne.children || [])), (xe.return = fe), xe);
    }
    function Ve(fe, xe, Ne, qe, Kt) {
      return xe === null || xe.tag !== 7
        ? ((xe = bs(Ne, fe.mode, qe, Kt)), (xe.return = fe), xe)
        : ((xe = m(xe, Ne)), (xe.return = fe), xe);
    }
    function $e(fe, xe, Ne) {
      if ((typeof xe == "string" && xe !== "") || typeof xe == "number" || typeof xe == "bigint")
        return ((xe = Gr("" + xe, fe.mode, Ne)), (xe.return = fe), xe);
      if (typeof xe == "object" && xe !== null) {
        switch (xe.$$typeof) {
          case v:
            return (
              (Ne = lo(xe.type, xe.key, xe.props, null, fe.mode, Ne)),
              Pd(Ne, xe),
              (Ne.return = fe),
              Ne
            );
          case k:
            return ((xe = jc(xe, fe.mode, Ne)), (xe.return = fe), xe);
          case W:
            return ((xe = co(xe)), $e(fe, xe, Ne));
        }
        if (de(xe) || se(xe)) return ((xe = bs(xe, fe.mode, Ne, null)), (xe.return = fe), xe);
        if (typeof xe.then == "function") return $e(fe, Wu(xe), Ne);
        if (xe.$$typeof === T) return $e(fe, Fe(fe, xe), Ne);
        Fu(fe, xe);
      }
      return null;
    }
    function Te(fe, xe, Ne, qe) {
      var Kt = xe !== null ? xe.key : null;
      if ((typeof Ne == "string" && Ne !== "") || typeof Ne == "number" || typeof Ne == "bigint")
        return Kt !== null ? null : V(fe, xe, "" + Ne, qe);
      if (typeof Ne == "object" && Ne !== null) {
        switch (Ne.$$typeof) {
          case v:
            return Ne.key === Kt ? ue(fe, xe, Ne, qe) : null;
          case k:
            return Ne.key === Kt ? we(fe, xe, Ne, qe) : null;
          case W:
            return ((Ne = co(Ne)), Te(fe, xe, Ne, qe));
        }
        if (de(Ne) || se(Ne)) return Kt !== null ? null : Ve(fe, xe, Ne, qe, null);
        if (typeof Ne.then == "function") return Te(fe, xe, Wu(Ne), qe);
        if (Ne.$$typeof === T) return Te(fe, xe, Fe(fe, Ne), qe);
        Fu(fe, Ne);
      }
      return null;
    }
    function Oe(fe, xe, Ne, qe, Kt) {
      if ((typeof qe == "string" && qe !== "") || typeof qe == "number" || typeof qe == "bigint")
        return ((fe = fe.get(Ne) || null), V(xe, fe, "" + qe, Kt));
      if (typeof qe == "object" && qe !== null) {
        switch (qe.$$typeof) {
          case v:
            return ((fe = fe.get(qe.key === null ? Ne : qe.key) || null), ue(xe, fe, qe, Kt));
          case k:
            return ((fe = fe.get(qe.key === null ? Ne : qe.key) || null), we(xe, fe, qe, Kt));
          case W:
            return ((qe = co(qe)), Oe(fe, xe, Ne, qe, Kt));
        }
        if (de(qe) || se(qe)) return ((fe = fe.get(Ne) || null), Ve(xe, fe, qe, Kt, null));
        if (typeof qe.then == "function") return Oe(fe, xe, Ne, Wu(qe), Kt);
        if (qe.$$typeof === T) return Oe(fe, xe, Ne, Fe(xe, qe), Kt);
        Fu(xe, qe);
      }
      return null;
    }
    function Zt(fe, xe, Ne, qe) {
      for (
        var Kt = null, Pn = null, Ht = xe, Gs = (xe = 0), bn = null;
        Ht !== null && Gs < Ne.length;
        Gs++
      ) {
        Ht.index > Gs ? ((bn = Ht), (Ht = null)) : (bn = Ht.sibling);
        var Bn = Te(fe, Ht, Ne[Gs], qe);
        if (Bn === null) {
          Ht === null && (Ht = bn);
          break;
        }
        t && Ht && Bn.alternate === null && s(fe, Ht),
          (xe = f(Bn, xe, Gs)),
          Pn === null ? (Kt = Bn) : (Pn.sibling = Bn),
          (Pn = Bn),
          (Ht = bn);
      }
      if (Gs === Ne.length) return (a(fe, Ht), dn && Xa(fe, Gs), Kt);
      if (Ht === null) {
        for (; Gs < Ne.length; Gs++)
          (Ht = $e(fe, Ne[Gs], qe)),
            Ht !== null &&
              ((xe = f(Ht, xe, Gs)), Pn === null ? (Kt = Ht) : (Pn.sibling = Ht), (Pn = Ht));
        return (dn && Xa(fe, Gs), Kt);
      }
      for (Ht = o(Ht); Gs < Ne.length; Gs++)
        (bn = Oe(Ht, fe, Gs, Ne[Gs], qe)),
          bn !== null &&
            (t && bn.alternate !== null && Ht.delete(bn.key === null ? Gs : bn.key),
            (xe = f(bn, xe, Gs)),
            Pn === null ? (Kt = bn) : (Pn.sibling = bn),
            (Pn = bn));
      return (
        t &&
          Ht.forEach(function (Ec) {
            return s(fe, Ec);
          }),
        dn && Xa(fe, Gs),
        Kt
      );
    }
    function ss(fe, xe, Ne, qe) {
      if (Ne == null) throw Error(c(151));
      for (
        var Kt = null, Pn = null, Ht = xe, Gs = (xe = 0), bn = null, Bn = Ne.next();
        Ht !== null && !Bn.done;
        Gs++, Bn = Ne.next()
      ) {
        Ht.index > Gs ? ((bn = Ht), (Ht = null)) : (bn = Ht.sibling);
        var Ec = Te(fe, Ht, Bn.value, qe);
        if (Ec === null) {
          Ht === null && (Ht = bn);
          break;
        }
        t && Ht && Ec.alternate === null && s(fe, Ht),
          (xe = f(Ec, xe, Gs)),
          Pn === null ? (Kt = Ec) : (Pn.sibling = Ec),
          (Pn = Ec),
          (Ht = bn);
      }
      if (Bn.done) return (a(fe, Ht), dn && Xa(fe, Gs), Kt);
      if (Ht === null) {
        for (; !Bn.done; Gs++, Bn = Ne.next())
          (Bn = $e(fe, Bn.value, qe)),
            Bn !== null &&
              ((xe = f(Bn, xe, Gs)), Pn === null ? (Kt = Bn) : (Pn.sibling = Bn), (Pn = Bn));
        return (dn && Xa(fe, Gs), Kt);
      }
      for (Ht = o(Ht); !Bn.done; Gs++, Bn = Ne.next())
        (Bn = Oe(Ht, fe, Gs, Bn.value, qe)),
          Bn !== null &&
            (t && Bn.alternate !== null && Ht.delete(Bn.key === null ? Gs : Bn.key),
            (xe = f(Bn, xe, Gs)),
            Pn === null ? (Kt = Bn) : (Pn.sibling = Bn),
            (Pn = Bn));
      return (
        t &&
          Ht.forEach(function (ES) {
            return s(fe, ES);
          }),
        dn && Xa(fe, Gs),
        Kt
      );
    }
    function rl(fe, xe, Ne, qe) {
      if (
        (typeof Ne == "object" &&
          Ne !== null &&
          Ne.type === A &&
          Ne.key === null &&
          (Ne = Ne.props.children),
        typeof Ne == "object" && Ne !== null)
      ) {
        switch (Ne.$$typeof) {
          case v:
            e: {
              for (var Kt = Ne.key; xe !== null; ) {
                if (xe.key === Kt) {
                  if (((Kt = Ne.type), Kt === A)) {
                    if (xe.tag === 7) {
                      a(fe, xe.sibling),
                        (qe = m(xe, Ne.props.children)),
                        (qe.return = fe),
                        (fe = qe);
                      break e;
                    }
                  } else if (
                    xe.elementType === Kt ||
                    (typeof Kt == "object" &&
                      Kt !== null &&
                      Kt.$$typeof === W &&
                      co(Kt) === xe.type)
                  ) {
                    a(fe, xe.sibling),
                      (qe = m(xe, Ne.props)),
                      Pd(qe, Ne),
                      (qe.return = fe),
                      (fe = qe);
                    break e;
                  }
                  a(fe, xe);
                  break;
                } else s(fe, xe);
                xe = xe.sibling;
              }
              Ne.type === A
                ? ((qe = bs(Ne.props.children, fe.mode, qe, Ne.key)), (qe.return = fe), (fe = qe))
                : ((qe = lo(Ne.type, Ne.key, Ne.props, null, fe.mode, qe)),
                  Pd(qe, Ne),
                  (qe.return = fe),
                  (fe = qe));
            }
            return R(fe);
          case k:
            e: {
              for (Kt = Ne.key; xe !== null; ) {
                if (xe.key === Kt)
                  if (
                    xe.tag === 4 &&
                    xe.stateNode.containerInfo === Ne.containerInfo &&
                    xe.stateNode.implementation === Ne.implementation
                  ) {
                    a(fe, xe.sibling), (qe = m(xe, Ne.children || [])), (qe.return = fe), (fe = qe);
                    break e;
                  } else {
                    a(fe, xe);
                    break;
                  }
                else s(fe, xe);
                xe = xe.sibling;
              }
              (qe = jc(Ne, fe.mode, qe)), (qe.return = fe), (fe = qe);
            }
            return R(fe);
          case W:
            return ((Ne = co(Ne)), rl(fe, xe, Ne, qe));
        }
        if (de(Ne)) return Zt(fe, xe, Ne, qe);
        if (se(Ne)) {
          if (((Kt = se(Ne)), typeof Kt != "function")) throw Error(c(150));
          return ((Ne = Kt.call(Ne)), ss(fe, xe, Ne, qe));
        }
        if (typeof Ne.then == "function") return rl(fe, xe, Wu(Ne), qe);
        if (Ne.$$typeof === T) return rl(fe, xe, Fe(fe, Ne), qe);
        Fu(fe, Ne);
      }
      return (typeof Ne == "string" && Ne !== "") || typeof Ne == "number" || typeof Ne == "bigint"
        ? ((Ne = "" + Ne),
          xe !== null && xe.tag === 6
            ? (a(fe, xe.sibling), (qe = m(xe, Ne)), (qe.return = fe), (fe = qe))
            : (a(fe, xe), (qe = Gr(Ne, fe.mode, qe)), (qe.return = fe), (fe = qe)),
          R(fe))
        : a(fe, xe);
    }
    return function (fe, xe, Ne, qe) {
      try {
        Ed = 0;
        var Kt = rl(fe, xe, Ne, qe);
        return ((Go = null), Kt);
      } catch (Ht) {
        if (Ht === Ho || Ht === Gu) throw Ht;
        var Pn = ms(29, Ht, null, fe.mode);
        return ((Pn.lanes = qe), (Pn.return = fe), Pn);
      } finally {
      }
    };
  }
  var uo = Km(!0),
    Jm = Km(!1),
    gc = !1;
  function Nx(t) {
    t.updateQueue = {
      baseState: t.memoizedState,
      firstBaseUpdate: null,
      lastBaseUpdate: null,
      shared: { pending: null, lanes: 0, hiddenCallbacks: null },
      callbacks: null,
    };
  }
  function wx(t, s) {
    (t = t.updateQueue),
      s.updateQueue === t &&
        (s.updateQueue = {
          baseState: t.baseState,
          firstBaseUpdate: t.firstBaseUpdate,
          lastBaseUpdate: t.lastBaseUpdate,
          shared: t.shared,
          callbacks: null,
        });
  }
  function fc(t) {
    return { lane: t, tag: 0, payload: null, callback: null, next: null };
  }
  function yc(t, s, a) {
    var o = t.updateQueue;
    if (o === null) return null;
    if (((o = o.shared), (Wn & 2) !== 0)) {
      var m = o.pending;
      return (
        m === null ? (s.next = s) : ((s.next = m.next), (m.next = s)),
        (o.pending = s),
        (s = no(t)),
        Eo(t, null, a),
        s
      );
    }
    return (so(t, o, s, a), no(t));
  }
  function Bd(t, s, a) {
    if (((s = s.updateQueue), s !== null && ((s = s.shared), (a & 4194048) !== 0))) {
      var o = s.lanes;
      (o &= t.pendingLanes), (a |= o), (s.lanes = a), Ds(t, a);
    }
  }
  function Mx(t, s) {
    var a = t.updateQueue,
      o = t.alternate;
    if (o !== null && ((o = o.updateQueue), a === o)) {
      var m = null,
        f = null;
      if (((a = a.firstBaseUpdate), a !== null)) {
        do {
          var R = { lane: a.lane, tag: a.tag, payload: a.payload, callback: null, next: null };
          f === null ? (m = f = R) : (f = f.next = R), (a = a.next);
        } while (a !== null);
        f === null ? (m = f = s) : (f = f.next = s);
      } else m = f = s;
      (a = {
        baseState: o.baseState,
        firstBaseUpdate: m,
        lastBaseUpdate: f,
        shared: o.shared,
        callbacks: o.callbacks,
      }),
        (t.updateQueue = a);
      return;
    }
    (t = a.lastBaseUpdate),
      t === null ? (a.firstBaseUpdate = s) : (t.next = s),
      (a.lastBaseUpdate = s);
  }
  var Ax = !1;
  function Od() {
    if (Ax) {
      var t = Lo;
      if (t !== null) throw t;
    }
  }
  function Ld(t, s, a, o) {
    Ax = !1;
    var m = t.updateQueue;
    gc = !1;
    var f = m.firstBaseUpdate,
      R = m.lastBaseUpdate,
      V = m.shared.pending;
    if (V !== null) {
      m.shared.pending = null;
      var ue = V,
        we = ue.next;
      (ue.next = null), R === null ? (f = we) : (R.next = we), (R = ue);
      var Ve = t.alternate;
      Ve !== null &&
        ((Ve = Ve.updateQueue),
        (V = Ve.lastBaseUpdate),
        V !== R &&
          (V === null ? (Ve.firstBaseUpdate = we) : (V.next = we), (Ve.lastBaseUpdate = ue)));
    }
    if (f !== null) {
      var $e = m.baseState;
      (R = 0), (Ve = we = ue = null), (V = f);
      do {
        var Te = V.lane & -536870913,
          Oe = Te !== V.lane;
        if (Oe ? (mn & Te) === Te : (o & Te) === Te) {
          Te !== 0 && Te === Oo && (Ax = !0),
            Ve !== null &&
              (Ve = Ve.next =
                { lane: 0, tag: V.tag, payload: V.payload, callback: null, next: null });
          e: {
            var Zt = t,
              ss = V;
            Te = s;
            var rl = a;
            switch (ss.tag) {
              case 1:
                if (((Zt = ss.payload), typeof Zt == "function")) {
                  $e = Zt.call(rl, $e, Te);
                  break e;
                }
                $e = Zt;
                break e;
              case 3:
                Zt.flags = (Zt.flags & -65537) | 128;
              case 0:
                if (
                  ((Zt = ss.payload),
                  (Te = typeof Zt == "function" ? Zt.call(rl, $e, Te) : Zt),
                  Te == null)
                )
                  break e;
                $e = g({}, $e, Te);
                break e;
              case 2:
                gc = !0;
            }
          }
          (Te = V.callback),
            Te !== null &&
              ((t.flags |= 64),
              Oe && (t.flags |= 8192),
              (Oe = m.callbacks),
              Oe === null ? (m.callbacks = [Te]) : Oe.push(Te));
        } else
          (Oe = { lane: Te, tag: V.tag, payload: V.payload, callback: V.callback, next: null }),
            Ve === null ? ((we = Ve = Oe), (ue = $e)) : (Ve = Ve.next = Oe),
            (R |= Te);
        if (((V = V.next), V === null)) {
          if (((V = m.shared.pending), V === null)) break;
          (Oe = V),
            (V = Oe.next),
            (Oe.next = null),
            (m.lastBaseUpdate = Oe),
            (m.shared.pending = null);
        }
      } while (!0);
      Ve === null && (ue = $e),
        (m.baseState = ue),
        (m.firstBaseUpdate = we),
        (m.lastBaseUpdate = Ve),
        f === null && (m.shared.lanes = 0),
        (kc |= R),
        (t.lanes = R),
        (t.memoizedState = $e);
    }
  }
  function qm(t, s) {
    if (typeof t != "function") throw Error(c(191, t));
    t.call(s);
  }
  function Xm(t, s) {
    var a = t.callbacks;
    if (a !== null) for (t.callbacks = null, t = 0; t < a.length; t++) qm(a[t], s);
  }
  var Yo = O(null),
    Uu = O(0);
  function $m(t, s) {
    (t = tc), ie(Uu, t), ie(Yo, s), (tc = t | s.baseLanes);
  }
  function Dx() {
    ie(Uu, tc), ie(Yo, Yo.current);
  }
  function Tx() {
    (tc = Uu.current), ne(Yo), ne(Uu);
  }
  var Da = O(null),
    Ha = null;
  function vc(t) {
    var s = t.alternate;
    ie(ei, ei.current & 1),
      ie(Da, t),
      Ha === null && (s === null || Yo.current !== null || s.memoizedState !== null) && (Ha = t);
  }
  function zx(t) {
    ie(ei, ei.current), ie(Da, t), Ha === null && (Ha = t);
  }
  function _m(t) {
    t.tag === 22 ? (ie(ei, ei.current), ie(Da, t), Ha === null && (Ha = t)) : Ic();
  }
  function Ic() {
    ie(ei, ei.current), ie(Da, Da.current);
  }
  function Ta(t) {
    ne(Da), Ha === t && (Ha = null), ne(ei);
  }
  var ei = O(0);
  function Qu(t) {
    for (var s = t; s !== null; ) {
      if (s.tag === 13) {
        var a = s.memoizedState;
        if (a !== null && ((a = a.dehydrated), a === null || Oj(a) || Lj(a))) return s;
      } else if (
        s.tag === 19 &&
        (s.memoizedProps.revealOrder === "forwards" ||
          s.memoizedProps.revealOrder === "backwards" ||
          s.memoizedProps.revealOrder === "unstable_legacy-backwards" ||
          s.memoizedProps.revealOrder === "together")
      ) {
        if ((s.flags & 128) !== 0) return s;
      } else if (s.child !== null) {
        (s.child.return = s), (s = s.child);
        continue;
      }
      if (s === t) break;
      for (; s.sibling === null; ) {
        if (s.return === null || s.return === t) return null;
        s = s.return;
      }
      (s.sibling.return = s.return), (s = s.sibling);
    }
    return null;
  }
  var Vr = 0,
    Es = null,
    il = null,
    ci = null,
    Vu = !1,
    Wo = !1,
    ho = !1,
    Ku = 0,
    Hd = 0,
    Fo = null,
    k1 = 0;
  function Ul() {
    throw Error(c(321));
  }
  function Rx(t, s) {
    if (s === null) return !1;
    for (var a = 0; a < s.length && a < t.length; a++) if (!Ti(t[a], s[a])) return !1;
    return !0;
  }
  function Zx(t, s, a, o, m, f) {
    return (
      (Vr = f),
      (Es = s),
      (s.memoizedState = null),
      (s.updateQueue = null),
      (s.lanes = 0),
      (B.H = t === null || t.memoizedState === null ? Pb : Jx),
      (ho = !1),
      (f = a(o, m)),
      (ho = !1),
      Wo && (f = tb(s, a, o, m)),
      eb(t),
      f
    );
  }
  function eb(t) {
    B.H = Wd;
    var s = il !== null && il.next !== null;
    if (((Vr = 0), (ci = il = Es = null), (Vu = !1), (Hd = 0), (Fo = null), s)) throw Error(c(300));
    t === null || oi || ((t = t.dependencies), t !== null && ao(t) && (oi = !0));
  }
  function tb(t, s, a, o) {
    Es = t;
    var m = 0;
    do {
      if ((Wo && (Fo = null), (Hd = 0), (Wo = !1), 25 <= m)) throw Error(c(301));
      if (((m += 1), (ci = il = null), t.updateQueue != null)) {
        var f = t.updateQueue;
        (f.lastEffect = null),
          (f.events = null),
          (f.stores = null),
          f.memoCache != null && (f.memoCache.index = 0);
      }
      (B.H = Bb), (f = s(a, o));
    } while (Wo);
    return f;
  }
  function N1() {
    var t = B.H,
      s = t.useState()[0];
    return (
      (s = typeof s.then == "function" ? Gd(s) : s),
      (t = t.useState()[0]),
      (il !== null ? il.memoizedState : null) !== t && (Es.flags |= 1024),
      s
    );
  }
  function Ex() {
    var t = Ku !== 0;
    return ((Ku = 0), t);
  }
  function Px(t, s, a) {
    (s.updateQueue = t.updateQueue), (s.flags &= -2053), (t.lanes &= ~a);
  }
  function Bx(t) {
    if (Vu) {
      for (t = t.memoizedState; t !== null; ) {
        var s = t.queue;
        s !== null && (s.pending = null), (t = t.next);
      }
      Vu = !1;
    }
    (Vr = 0), (ci = il = Es = null), (Wo = !1), (Hd = Ku = 0), (Fo = null);
  }
  function Xi() {
    var t = { memoizedState: null, baseState: null, baseQueue: null, queue: null, next: null };
    return (ci === null ? (Es.memoizedState = ci = t) : (ci = ci.next = t), ci);
  }
  function ti() {
    if (il === null) {
      var t = Es.alternate;
      t = t !== null ? t.memoizedState : null;
    } else t = il.next;
    var s = ci === null ? Es.memoizedState : ci.next;
    if (s !== null) (ci = s), (il = t);
    else {
      if (t === null) throw Es.alternate === null ? Error(c(467)) : Error(c(310));
      (il = t),
        (t = {
          memoizedState: il.memoizedState,
          baseState: il.baseState,
          baseQueue: il.baseQueue,
          queue: il.queue,
          next: null,
        }),
        ci === null ? (Es.memoizedState = ci = t) : (ci = ci.next = t);
    }
    return ci;
  }
  function Ju() {
    return { lastEffect: null, events: null, stores: null, memoCache: null };
  }
  function Gd(t) {
    var s = Hd;
    return (
      (Hd += 1),
      Fo === null && (Fo = []),
      (t = Um(Fo, t, s)),
      (s = Es),
      (ci === null ? s.memoizedState : ci.next) === null &&
        ((s = s.alternate), (B.H = s === null || s.memoizedState === null ? Pb : Jx)),
      t
    );
  }
  function qu(t) {
    if (t !== null && typeof t == "object") {
      if (typeof t.then == "function") return Gd(t);
      if (t.$$typeof === T) return P(t);
    }
    throw Error(c(438, String(t)));
  }
  function Ox(t) {
    var s = null,
      a = Es.updateQueue;
    if ((a !== null && (s = a.memoCache), s == null)) {
      var o = Es.alternate;
      o !== null &&
        ((o = o.updateQueue),
        o !== null &&
          ((o = o.memoCache),
          o != null &&
            (s = {
              data: o.data.map(function (m) {
                return m.slice();
              }),
              index: 0,
            })));
    }
    if (
      (s == null && (s = { data: [], index: 0 }),
      a === null && ((a = Ju()), (Es.updateQueue = a)),
      (a.memoCache = s),
      (a = s.data[s.index]),
      a === void 0)
    )
      for (a = s.data[s.index] = Array(t), o = 0; o < t; o++) a[o] = oe;
    return (s.index++, a);
  }
  function Kr(t, s) {
    return typeof s == "function" ? s(t) : s;
  }
  function Xu(t) {
    var s = ti();
    return Lx(s, il, t);
  }
  function Lx(t, s, a) {
    var o = t.queue;
    if (o === null) throw Error(c(311));
    o.lastRenderedReducer = a;
    var m = t.baseQueue,
      f = o.pending;
    if (f !== null) {
      if (m !== null) {
        var R = m.next;
        (m.next = f.next), (f.next = R);
      }
      (s.baseQueue = m = f), (o.pending = null);
    }
    if (((f = t.baseState), m === null)) t.memoizedState = f;
    else {
      s = m.next;
      var V = (R = null),
        ue = null,
        we = s,
        Ve = !1;
      do {
        var $e = we.lane & -536870913;
        if ($e !== we.lane ? (mn & $e) === $e : (Vr & $e) === $e) {
          var Te = we.revertLane;
          if (Te === 0)
            ue !== null &&
              (ue = ue.next =
                {
                  lane: 0,
                  revertLane: 0,
                  gesture: null,
                  action: we.action,
                  hasEagerState: we.hasEagerState,
                  eagerState: we.eagerState,
                  next: null,
                }),
              $e === Oo && (Ve = !0);
          else if ((Vr & Te) === Te) {
            (we = we.next), Te === Oo && (Ve = !0);
            continue;
          } else
            ($e = {
              lane: 0,
              revertLane: we.revertLane,
              gesture: null,
              action: we.action,
              hasEagerState: we.hasEagerState,
              eagerState: we.eagerState,
              next: null,
            }),
              ue === null ? ((V = ue = $e), (R = f)) : (ue = ue.next = $e),
              (Es.lanes |= Te),
              (kc |= Te);
          ($e = we.action), ho && a(f, $e), (f = we.hasEagerState ? we.eagerState : a(f, $e));
        } else
          (Te = {
            lane: $e,
            revertLane: we.revertLane,
            gesture: we.gesture,
            action: we.action,
            hasEagerState: we.hasEagerState,
            eagerState: we.eagerState,
            next: null,
          }),
            ue === null ? ((V = ue = Te), (R = f)) : (ue = ue.next = Te),
            (Es.lanes |= $e),
            (kc |= $e);
        we = we.next;
      } while (we !== null && we !== s);
      if (
        (ue === null ? (R = f) : (ue.next = V),
        !Ti(f, t.memoizedState) && ((oi = !0), Ve && ((a = Lo), a !== null)))
      )
        throw a;
      (t.memoizedState = f), (t.baseState = R), (t.baseQueue = ue), (o.lastRenderedState = f);
    }
    return (m === null && (o.lanes = 0), [t.memoizedState, o.dispatch]);
  }
  function Hx(t) {
    var s = ti(),
      a = s.queue;
    if (a === null) throw Error(c(311));
    a.lastRenderedReducer = t;
    var o = a.dispatch,
      m = a.pending,
      f = s.memoizedState;
    if (m !== null) {
      a.pending = null;
      var R = (m = m.next);
      do (f = t(f, R.action)), (R = R.next);
      while (R !== m);
      Ti(f, s.memoizedState) || (oi = !0),
        (s.memoizedState = f),
        s.baseQueue === null && (s.baseState = f),
        (a.lastRenderedState = f);
    }
    return [f, o];
  }
  function sb(t, s, a) {
    var o = Es,
      m = ti(),
      f = dn;
    if (f) {
      if (a === void 0) throw Error(c(407));
      a = a();
    } else a = s();
    var R = !Ti((il || m).memoizedState, a);
    if (
      (R && ((m.memoizedState = a), (oi = !0)),
      (m = m.queue),
      Wx(ib.bind(null, o, m, t), [t]),
      m.getSnapshot !== s || R || (ci !== null && ci.memoizedState.tag & 1))
    ) {
      if (
        ((o.flags |= 2048),
        Uo(9, { destroy: void 0 }, lb.bind(null, o, m, a, s), null),
        hl === null)
      )
        throw Error(c(349));
      f || (Vr & 127) !== 0 || nb(o, s, a);
    }
    return a;
  }
  function nb(t, s, a) {
    (t.flags |= 16384),
      (t = { getSnapshot: s, value: a }),
      (s = Es.updateQueue),
      s === null
        ? ((s = Ju()), (Es.updateQueue = s), (s.stores = [t]))
        : ((a = s.stores), a === null ? (s.stores = [t]) : a.push(t));
  }
  function lb(t, s, a, o) {
    (s.value = a), (s.getSnapshot = o), ab(s) && rb(t);
  }
  function ib(t, s, a) {
    return a(function () {
      ab(s) && rb(t);
    });
  }
  function ab(t) {
    var s = t.getSnapshot;
    t = t.value;
    try {
      var a = s();
      return !Ti(t, a);
    } catch {
      return !0;
    }
  }
  function rb(t) {
    var s = mr(t, 2);
    s !== null && ba(s, t, 2);
  }
  function Gx(t) {
    var s = Xi();
    if (typeof t == "function") {
      var a = t;
      if (((t = a()), ho)) {
        It(!0);
        try {
          a();
        } finally {
          It(!1);
        }
      }
    }
    return (
      (s.memoizedState = s.baseState = t),
      (s.queue = {
        pending: null,
        lanes: 0,
        dispatch: null,
        lastRenderedReducer: Kr,
        lastRenderedState: t,
      }),
      s
    );
  }
  function cb(t, s, a, o) {
    return ((t.baseState = a), Lx(t, il, typeof o == "function" ? o : Kr));
  }
  function w1(t, s, a, o, m) {
    if (eh(t)) throw Error(c(485));
    if (((t = s.action), t !== null)) {
      var f = {
        payload: m,
        action: t,
        next: null,
        isTransition: !0,
        status: "pending",
        value: null,
        reason: null,
        listeners: [],
        then: function (R) {
          f.listeners.push(R);
        },
      };
      B.T !== null ? a(!0) : (f.isTransition = !1),
        o(f),
        (a = s.pending),
        a === null
          ? ((f.next = s.pending = f), ob(s, f))
          : ((f.next = a.next), (s.pending = a.next = f));
    }
  }
  function ob(t, s) {
    var a = s.action,
      o = s.payload,
      m = t.state;
    if (s.isTransition) {
      var f = B.T,
        R = {};
      B.T = R;
      try {
        var V = a(m, o),
          ue = B.S;
        ue !== null && ue(R, V), db(t, s, V);
      } catch (we) {
        Yx(t, s, we);
      } finally {
        f !== null && R.types !== null && (f.types = R.types), (B.T = f);
      }
    } else
      try {
        (f = a(m, o)), db(t, s, f);
      } catch (we) {
        Yx(t, s, we);
      }
  }
  function db(t, s, a) {
    a !== null && typeof a == "object" && typeof a.then == "function"
      ? a.then(
          function (o) {
            ub(t, s, o);
          },
          function (o) {
            return Yx(t, s, o);
          },
        )
      : ub(t, s, a);
  }
  function ub(t, s, a) {
    (s.status = "fulfilled"),
      (s.value = a),
      hb(s),
      (t.state = a),
      (s = t.pending),
      s !== null &&
        ((a = s.next), a === s ? (t.pending = null) : ((a = a.next), (s.next = a), ob(t, a)));
  }
  function Yx(t, s, a) {
    var o = t.pending;
    if (((t.pending = null), o !== null)) {
      o = o.next;
      do (s.status = "rejected"), (s.reason = a), hb(s), (s = s.next);
      while (s !== o);
    }
    t.action = null;
  }
  function hb(t) {
    t = t.listeners;
    for (var s = 0; s < t.length; s++) (0, t[s])();
  }
  function xb(t, s) {
    return s;
  }
  function jb(t, s) {
    if (dn) {
      var a = hl.formState;
      if (a !== null) {
        e: {
          var o = Es;
          if (dn) {
            if (ul) {
              t: {
                for (var m = ul, f = qi; m.nodeType !== 8; ) {
                  if (!f) {
                    m = null;
                    break t;
                  }
                  if (((m = Ga(m.nextSibling)), m === null)) {
                    m = null;
                    break t;
                  }
                }
                (f = m.data), (m = f === "F!" || f === "F" ? m : null);
              }
              if (m) {
                (ul = Ga(m.nextSibling)), (o = m.data === "F!");
                break e;
              }
            }
            fr(o);
          }
          o = !1;
        }
        o && (s = a[0]);
      }
    }
    return (
      (a = Xi()),
      (a.memoizedState = a.baseState = s),
      (o = {
        pending: null,
        lanes: 0,
        dispatch: null,
        lastRenderedReducer: xb,
        lastRenderedState: s,
      }),
      (a.queue = o),
      (a = Rb.bind(null, Es, o)),
      (o.dispatch = a),
      (o = Gx(!1)),
      (f = Kx.bind(null, Es, !1, o.queue)),
      (o = Xi()),
      (m = { state: s, dispatch: null, action: t, pending: null }),
      (o.queue = m),
      (a = w1.bind(null, Es, m, f, a)),
      (m.dispatch = a),
      (o.memoizedState = t),
      [s, a, !1]
    );
  }
  function pb(t) {
    var s = ti();
    return mb(s, il, t);
  }
  function mb(t, s, a) {
    if (
      ((s = Lx(t, s, xb)[0]),
      (t = Xu(Kr)[0]),
      typeof s == "object" && s !== null && typeof s.then == "function")
    )
      try {
        var o = Gd(s);
      } catch (R) {
        throw R === Ho ? Gu : R;
      }
    else o = s;
    s = ti();
    var m = s.queue,
      f = m.dispatch;
    return (
      a !== s.memoizedState &&
        ((Es.flags |= 2048), Uo(9, { destroy: void 0 }, M1.bind(null, m, a), null)),
      [o, f, t]
    );
  }
  function M1(t, s) {
    t.action = s;
  }
  function bb(t) {
    var s = ti(),
      a = il;
    if (a !== null) return mb(s, a, t);
    ti(), (s = s.memoizedState), (a = ti());
    var o = a.queue.dispatch;
    return ((a.memoizedState = t), [s, o, !1]);
  }
  function Uo(t, s, a, o) {
    return (
      (t = { tag: t, create: a, deps: o, inst: s, next: null }),
      (s = Es.updateQueue),
      s === null && ((s = Ju()), (Es.updateQueue = s)),
      (a = s.lastEffect),
      a === null
        ? (s.lastEffect = t.next = t)
        : ((o = a.next), (a.next = t), (t.next = o), (s.lastEffect = t)),
      t
    );
  }
  function gb() {
    return ti().memoizedState;
  }
  function $u(t, s, a, o) {
    var m = Xi();
    (Es.flags |= t), (m.memoizedState = Uo(1 | s, { destroy: void 0 }, a, o === void 0 ? null : o));
  }
  function _u(t, s, a, o) {
    var m = ti();
    o = o === void 0 ? null : o;
    var f = m.memoizedState.inst;
    il !== null && o !== null && Rx(o, il.memoizedState.deps)
      ? (m.memoizedState = Uo(s, f, a, o))
      : ((Es.flags |= t), (m.memoizedState = Uo(1 | s, f, a, o)));
  }
  function fb(t, s) {
    $u(8390656, 8, t, s);
  }
  function Wx(t, s) {
    _u(2048, 8, t, s);
  }
  function A1(t) {
    Es.flags |= 4;
    var s = Es.updateQueue;
    if (s === null) (s = Ju()), (Es.updateQueue = s), (s.events = [t]);
    else {
      var a = s.events;
      a === null ? (s.events = [t]) : a.push(t);
    }
  }
  function yb(t) {
    var s = ti().memoizedState;
    return (
      A1({ ref: s, nextImpl: t }),
      function () {
        if ((Wn & 2) !== 0) throw Error(c(440));
        return s.impl.apply(void 0, arguments);
      }
    );
  }
  function vb(t, s) {
    return _u(4, 2, t, s);
  }
  function Ib(t, s) {
    return _u(4, 4, t, s);
  }
  function Cb(t, s) {
    if (typeof s == "function") {
      t = t();
      var a = s(t);
      return function () {
        typeof a == "function" ? a() : s(null);
      };
    }
    if (s != null)
      return (
        (t = t()),
        (s.current = t),
        function () {
          s.current = null;
        }
      );
  }
  function Sb(t, s, a) {
    (a = a != null ? a.concat([t]) : null), _u(4, 4, Cb.bind(null, s, t), a);
  }
  function Fx() {}
  function kb(t, s) {
    var a = ti();
    s = s === void 0 ? null : s;
    var o = a.memoizedState;
    return s !== null && Rx(s, o[1]) ? o[0] : ((a.memoizedState = [t, s]), t);
  }
  function Nb(t, s) {
    var a = ti();
    s = s === void 0 ? null : s;
    var o = a.memoizedState;
    if (s !== null && Rx(s, o[1])) return o[0];
    if (((o = t()), ho)) {
      It(!0);
      try {
        t();
      } finally {
        It(!1);
      }
    }
    return ((a.memoizedState = [o, s]), o);
  }
  function Ux(t, s, a) {
    return a === void 0 || ((Vr & 1073741824) !== 0 && (mn & 261930) === 0)
      ? (t.memoizedState = s)
      : ((t.memoizedState = a), (t = wg()), (Es.lanes |= t), (kc |= t), a);
  }
  function wb(t, s, a, o) {
    return Ti(a, s)
      ? a
      : Yo.current !== null
        ? ((t = Ux(t, a, o)), Ti(t, s) || (oi = !0), t)
        : (Vr & 42) === 0 || ((Vr & 1073741824) !== 0 && (mn & 261930) === 0)
          ? ((oi = !0), (t.memoizedState = a))
          : ((t = wg()), (Es.lanes |= t), (kc |= t), s);
  }
  function Mb(t, s, a, o, m) {
    var f = Y.p;
    Y.p = f !== 0 && 8 > f ? f : 8;
    var R = B.T,
      V = {};
    (B.T = V), Kx(t, !1, s, a);
    try {
      var ue = m(),
        we = B.S;
      if (
        (we !== null && we(V, ue),
        ue !== null && typeof ue == "object" && typeof ue.then == "function")
      ) {
        var Ve = S1(ue, o);
        Yd(t, s, Ve, Za(t));
      } else Yd(t, s, o, Za(t));
    } catch ($e) {
      Yd(t, s, { then: function () {}, status: "rejected", reason: $e }, Za());
    } finally {
      (Y.p = f), R !== null && V.types !== null && (R.types = V.types), (B.T = R);
    }
  }
  function D1() {}
  function Qx(t, s, a, o) {
    if (t.tag !== 5) throw Error(c(476));
    var m = Ab(t).queue;
    Mb(
      t,
      m,
      s,
      Q,
      a === null
        ? D1
        : function () {
            return (Db(t), a(o));
          },
    );
  }
  function Ab(t) {
    var s = t.memoizedState;
    if (s !== null) return s;
    s = {
      memoizedState: Q,
      baseState: Q,
      baseQueue: null,
      queue: {
        pending: null,
        lanes: 0,
        dispatch: null,
        lastRenderedReducer: Kr,
        lastRenderedState: Q,
      },
      next: null,
    };
    var a = {};
    return (
      (s.next = {
        memoizedState: a,
        baseState: a,
        baseQueue: null,
        queue: {
          pending: null,
          lanes: 0,
          dispatch: null,
          lastRenderedReducer: Kr,
          lastRenderedState: a,
        },
        next: null,
      }),
      (t.memoizedState = s),
      (t = t.alternate),
      t !== null && (t.memoizedState = s),
      s
    );
  }
  function Db(t) {
    var s = Ab(t);
    s.next === null && (s = t.alternate.memoizedState), Yd(t, s.next.queue, {}, Za());
  }
  function Vx() {
    return P(iu);
  }
  function Tb() {
    return ti().memoizedState;
  }
  function zb() {
    return ti().memoizedState;
  }
  function T1(t) {
    for (var s = t.return; s !== null; ) {
      switch (s.tag) {
        case 24:
        case 3:
          var a = Za();
          t = fc(a);
          var o = yc(s, t, a);
          o !== null && (ba(o, s, a), Bd(o, s, a)), (s = { cache: Ix() }), (t.payload = s);
          return;
      }
      s = s.return;
    }
  }
  function z1(t, s, a) {
    var o = Za();
    (a = {
      lane: o,
      revertLane: 0,
      gesture: null,
      action: a,
      hasEagerState: !1,
      eagerState: null,
      next: null,
    }),
      eh(t) ? Zb(s, a) : ((a = Ja(t, s, a, o)), a !== null && (ba(a, t, o), Eb(a, s, o)));
  }
  function Rb(t, s, a) {
    var o = Za();
    Yd(t, s, a, o);
  }
  function Yd(t, s, a, o) {
    var m = {
      lane: o,
      revertLane: 0,
      gesture: null,
      action: a,
      hasEagerState: !1,
      eagerState: null,
      next: null,
    };
    if (eh(t)) Zb(s, m);
    else {
      var f = t.alternate;
      if (
        t.lanes === 0 &&
        (f === null || f.lanes === 0) &&
        ((f = s.lastRenderedReducer), f !== null)
      )
        try {
          var R = s.lastRenderedState,
            V = f(R, a);
          if (((m.hasEagerState = !0), (m.eagerState = V), Ti(V, R)))
            return (so(t, s, m, 0), hl === null && La(), !1);
        } catch {
        } finally {
        }
      if (((a = Ja(t, s, m, o)), a !== null)) return (ba(a, t, o), Eb(a, s, o), !0);
    }
    return !1;
  }
  function Kx(t, s, a, o) {
    if (
      ((o = {
        lane: 2,
        revertLane: Nj(),
        gesture: null,
        action: o,
        hasEagerState: !1,
        eagerState: null,
        next: null,
      }),
      eh(t))
    ) {
      if (s) throw Error(c(479));
    } else (s = Ja(t, a, o, 2)), s !== null && ba(s, t, 2);
  }
  function eh(t) {
    var s = t.alternate;
    return t === Es || (s !== null && s === Es);
  }
  function Zb(t, s) {
    Wo = Vu = !0;
    var a = t.pending;
    a === null ? (s.next = s) : ((s.next = a.next), (a.next = s)), (t.pending = s);
  }
  function Eb(t, s, a) {
    if ((a & 4194048) !== 0) {
      var o = s.lanes;
      (o &= t.pendingLanes), (a |= o), (s.lanes = a), Ds(t, a);
    }
  }
  var Wd = {
    readContext: P,
    use: qu,
    useCallback: Ul,
    useContext: Ul,
    useEffect: Ul,
    useImperativeHandle: Ul,
    useLayoutEffect: Ul,
    useInsertionEffect: Ul,
    useMemo: Ul,
    useReducer: Ul,
    useRef: Ul,
    useState: Ul,
    useDebugValue: Ul,
    useDeferredValue: Ul,
    useTransition: Ul,
    useSyncExternalStore: Ul,
    useId: Ul,
    useHostTransitionStatus: Ul,
    useFormState: Ul,
    useActionState: Ul,
    useOptimistic: Ul,
    useMemoCache: Ul,
    useCacheRefresh: Ul,
  };
  Wd.useEffectEvent = Ul;
  var Pb = {
      readContext: P,
      use: qu,
      useCallback: function (t, s) {
        return ((Xi().memoizedState = [t, s === void 0 ? null : s]), t);
      },
      useContext: P,
      useEffect: fb,
      useImperativeHandle: function (t, s, a) {
        (a = a != null ? a.concat([t]) : null), $u(4194308, 4, Cb.bind(null, s, t), a);
      },
      useLayoutEffect: function (t, s) {
        return $u(4194308, 4, t, s);
      },
      useInsertionEffect: function (t, s) {
        $u(4, 2, t, s);
      },
      useMemo: function (t, s) {
        var a = Xi();
        s = s === void 0 ? null : s;
        var o = t();
        if (ho) {
          It(!0);
          try {
            t();
          } finally {
            It(!1);
          }
        }
        return ((a.memoizedState = [o, s]), o);
      },
      useReducer: function (t, s, a) {
        var o = Xi();
        if (a !== void 0) {
          var m = a(s);
          if (ho) {
            It(!0);
            try {
              a(s);
            } finally {
              It(!1);
            }
          }
        } else m = s;
        return (
          (o.memoizedState = o.baseState = m),
          (t = {
            pending: null,
            lanes: 0,
            dispatch: null,
            lastRenderedReducer: t,
            lastRenderedState: m,
          }),
          (o.queue = t),
          (t = t.dispatch = z1.bind(null, Es, t)),
          [o.memoizedState, t]
        );
      },
      useRef: function (t) {
        var s = Xi();
        return ((t = { current: t }), (s.memoizedState = t));
      },
      useState: function (t) {
        t = Gx(t);
        var s = t.queue,
          a = Rb.bind(null, Es, s);
        return ((s.dispatch = a), [t.memoizedState, a]);
      },
      useDebugValue: Fx,
      useDeferredValue: function (t, s) {
        var a = Xi();
        return Ux(a, t, s);
      },
      useTransition: function () {
        var t = Gx(!1);
        return ((t = Mb.bind(null, Es, t.queue, !0, !1)), (Xi().memoizedState = t), [!1, t]);
      },
      useSyncExternalStore: function (t, s, a) {
        var o = Es,
          m = Xi();
        if (dn) {
          if (a === void 0) throw Error(c(407));
          a = a();
        } else {
          if (((a = s()), hl === null)) throw Error(c(349));
          (mn & 127) !== 0 || nb(o, s, a);
        }
        m.memoizedState = a;
        var f = { value: a, getSnapshot: s };
        return (
          (m.queue = f),
          fb(ib.bind(null, o, f, t), [t]),
          (o.flags |= 2048),
          Uo(9, { destroy: void 0 }, lb.bind(null, o, f, a, s), null),
          a
        );
      },
      useId: function () {
        var t = Xi(),
          s = hl.identifierPrefix;
        if (dn) {
          var a = Aa,
            o = Ma;
          (a = (o & ~(1 << (32 - pt(o) - 1))).toString(32) + a),
            (s = "_" + s + "R_" + a),
            (a = Ku++),
            0 < a && (s += "H" + a.toString(32)),
            (s += "_");
        } else (a = k1++), (s = "_" + s + "r_" + a.toString(32) + "_");
        return (t.memoizedState = s);
      },
      useHostTransitionStatus: Vx,
      useFormState: jb,
      useActionState: jb,
      useOptimistic: function (t) {
        var s = Xi();
        s.memoizedState = s.baseState = t;
        var a = {
          pending: null,
          lanes: 0,
          dispatch: null,
          lastRenderedReducer: null,
          lastRenderedState: null,
        };
        return ((s.queue = a), (s = Kx.bind(null, Es, !0, a)), (a.dispatch = s), [t, s]);
      },
      useMemoCache: Ox,
      useCacheRefresh: function () {
        return (Xi().memoizedState = T1.bind(null, Es));
      },
      useEffectEvent: function (t) {
        var s = Xi(),
          a = { impl: t };
        return (
          (s.memoizedState = a),
          function () {
            if ((Wn & 2) !== 0) throw Error(c(440));
            return a.impl.apply(void 0, arguments);
          }
        );
      },
    },
    Jx = {
      readContext: P,
      use: qu,
      useCallback: kb,
      useContext: P,
      useEffect: Wx,
      useImperativeHandle: Sb,
      useInsertionEffect: vb,
      useLayoutEffect: Ib,
      useMemo: Nb,
      useReducer: Xu,
      useRef: gb,
      useState: function () {
        return Xu(Kr);
      },
      useDebugValue: Fx,
      useDeferredValue: function (t, s) {
        var a = ti();
        return wb(a, il.memoizedState, t, s);
      },
      useTransition: function () {
        var t = Xu(Kr)[0],
          s = ti().memoizedState;
        return [typeof t == "boolean" ? t : Gd(t), s];
      },
      useSyncExternalStore: sb,
      useId: Tb,
      useHostTransitionStatus: Vx,
      useFormState: pb,
      useActionState: pb,
      useOptimistic: function (t, s) {
        var a = ti();
        return cb(a, il, t, s);
      },
      useMemoCache: Ox,
      useCacheRefresh: zb,
    };
  Jx.useEffectEvent = yb;
  var Bb = {
    readContext: P,
    use: qu,
    useCallback: kb,
    useContext: P,
    useEffect: Wx,
    useImperativeHandle: Sb,
    useInsertionEffect: vb,
    useLayoutEffect: Ib,
    useMemo: Nb,
    useReducer: Hx,
    useRef: gb,
    useState: function () {
      return Hx(Kr);
    },
    useDebugValue: Fx,
    useDeferredValue: function (t, s) {
      var a = ti();
      return il === null ? Ux(a, t, s) : wb(a, il.memoizedState, t, s);
    },
    useTransition: function () {
      var t = Hx(Kr)[0],
        s = ti().memoizedState;
      return [typeof t == "boolean" ? t : Gd(t), s];
    },
    useSyncExternalStore: sb,
    useId: Tb,
    useHostTransitionStatus: Vx,
    useFormState: bb,
    useActionState: bb,
    useOptimistic: function (t, s) {
      var a = ti();
      return il !== null ? cb(a, il, t, s) : ((a.baseState = t), [t, a.queue.dispatch]);
    },
    useMemoCache: Ox,
    useCacheRefresh: zb,
  };
  Bb.useEffectEvent = yb;
  function qx(t, s, a, o) {
    (s = t.memoizedState),
      (a = a(o, s)),
      (a = a == null ? s : g({}, s, a)),
      (t.memoizedState = a),
      t.lanes === 0 && (t.updateQueue.baseState = a);
  }
  var Xx = {
    enqueueSetState: function (t, s, a) {
      t = t._reactInternals;
      var o = Za(),
        m = fc(o);
      (m.payload = s),
        a != null && (m.callback = a),
        (s = yc(t, m, o)),
        s !== null && (ba(s, t, o), Bd(s, t, o));
    },
    enqueueReplaceState: function (t, s, a) {
      t = t._reactInternals;
      var o = Za(),
        m = fc(o);
      (m.tag = 1),
        (m.payload = s),
        a != null && (m.callback = a),
        (s = yc(t, m, o)),
        s !== null && (ba(s, t, o), Bd(s, t, o));
    },
    enqueueForceUpdate: function (t, s) {
      t = t._reactInternals;
      var a = Za(),
        o = fc(a);
      (o.tag = 2),
        s != null && (o.callback = s),
        (s = yc(t, o, a)),
        s !== null && (ba(s, t, a), Bd(s, t, a));
    },
  };
  function Ob(t, s, a, o, m, f, R) {
    return (
      (t = t.stateNode),
      typeof t.shouldComponentUpdate == "function"
        ? t.shouldComponentUpdate(o, f, R)
        : s.prototype && s.prototype.isPureReactComponent
          ? !Va(a, o) || !Va(m, f)
          : !0
    );
  }
  function Lb(t, s, a, o) {
    (t = s.state),
      typeof s.componentWillReceiveProps == "function" && s.componentWillReceiveProps(a, o),
      typeof s.UNSAFE_componentWillReceiveProps == "function" &&
        s.UNSAFE_componentWillReceiveProps(a, o),
      s.state !== t && Xx.enqueueReplaceState(s, s.state, null);
  }
  function xo(t, s) {
    var a = s;
    if ("ref" in s) {
      a = {};
      for (var o in s) o !== "ref" && (a[o] = s[o]);
    }
    if ((t = t.defaultProps)) {
      a === s && (a = g({}, a));
      for (var m in t) a[m] === void 0 && (a[m] = t[m]);
    }
    return a;
  }
  function Hb(t) {
    wt(t);
  }
  function Gb(t) {
    console.error(t);
  }
  function Yb(t) {
    wt(t);
  }
  function th(t, s) {
    try {
      var a = t.onUncaughtError;
      a(s.value, { componentStack: s.stack });
    } catch (o) {
      setTimeout(function () {
        throw o;
      });
    }
  }
  function Wb(t, s, a) {
    try {
      var o = t.onCaughtError;
      o(a.value, { componentStack: a.stack, errorBoundary: s.tag === 1 ? s.stateNode : null });
    } catch (m) {
      setTimeout(function () {
        throw m;
      });
    }
  }
  function $x(t, s, a) {
    return (
      (a = fc(a)),
      (a.tag = 3),
      (a.payload = { element: null }),
      (a.callback = function () {
        th(t, s);
      }),
      a
    );
  }
  function Fb(t) {
    return ((t = fc(t)), (t.tag = 3), t);
  }
  function Ub(t, s, a, o) {
    var m = a.type.getDerivedStateFromError;
    if (typeof m == "function") {
      var f = o.value;
      (t.payload = function () {
        return m(f);
      }),
        (t.callback = function () {
          Wb(s, a, o);
        });
    }
    var R = a.stateNode;
    R !== null &&
      typeof R.componentDidCatch == "function" &&
      (t.callback = function () {
        Wb(s, a, o),
          typeof m != "function" && (Nc === null ? (Nc = new Set([this])) : Nc.add(this));
        var V = o.stack;
        this.componentDidCatch(o.value, { componentStack: V !== null ? V : "" });
      });
  }
  function R1(t, s, a, o, m) {
    if (((a.flags |= 32768), o !== null && typeof o == "object" && typeof o.then == "function")) {
      if (((s = a.alternate), s !== null && Qr(s, a, m, !0), (a = Da.current), a !== null)) {
        switch (a.tag) {
          case 31:
          case 13:
            return (
              Ha === null ? xh() : a.alternate === null && Ql === 0 && (Ql = 3),
              (a.flags &= -257),
              (a.flags |= 65536),
              (a.lanes = m),
              o === Yu
                ? (a.flags |= 16384)
                : ((s = a.updateQueue),
                  s === null ? (a.updateQueue = new Set([o])) : s.add(o),
                  Cj(t, o, m)),
              !1
            );
          case 22:
            return (
              (a.flags |= 65536),
              o === Yu
                ? (a.flags |= 16384)
                : ((s = a.updateQueue),
                  s === null
                    ? ((s = { transitions: null, markerInstances: null, retryQueue: new Set([o]) }),
                      (a.updateQueue = s))
                    : ((a = s.retryQueue), a === null ? (s.retryQueue = new Set([o])) : a.add(o)),
                  Cj(t, o, m)),
              !1
            );
        }
        throw Error(c(435, a.tag));
      }
      return (Cj(t, o, m), xh(), !1);
    }
    if (dn)
      return (
        (s = Da.current),
        s !== null
          ? ((s.flags & 65536) === 0 && (s.flags |= 256),
            (s.flags |= 65536),
            (s.lanes = m),
            o !== Ad && ((t = Error(c(422), { cause: o })), bc(Ji(t, a))))
          : (o !== Ad && ((s = Error(c(423), { cause: o })), bc(Ji(s, a))),
            (t = t.current.alternate),
            (t.flags |= 65536),
            (m &= -m),
            (t.lanes |= m),
            (o = Ji(o, a)),
            (m = $x(t.stateNode, o, m)),
            Mx(t, m),
            Ql !== 4 && (Ql = 2)),
        !1
      );
    var f = Error(c(520), { cause: o });
    if (((f = Ji(f, a)), Xd === null ? (Xd = [f]) : Xd.push(f), Ql !== 4 && (Ql = 2), s === null))
      return !0;
    (o = Ji(o, a)), (a = s);
    do {
      switch (a.tag) {
        case 3:
          return (
            (a.flags |= 65536),
            (t = m & -m),
            (a.lanes |= t),
            (t = $x(a.stateNode, o, t)),
            Mx(a, t),
            !1
          );
        case 1:
          if (
            ((s = a.type),
            (f = a.stateNode),
            (a.flags & 128) === 0 &&
              (typeof s.getDerivedStateFromError == "function" ||
                (f !== null &&
                  typeof f.componentDidCatch == "function" &&
                  (Nc === null || !Nc.has(f)))))
          )
            return (
              (a.flags |= 65536),
              (m &= -m),
              (a.lanes |= m),
              (m = Fb(m)),
              Ub(m, t, a, o),
              Mx(a, m),
              !1
            );
      }
      a = a.return;
    } while (a !== null);
    return !1;
  }
  var _x = Error(c(461)),
    oi = !1;
  function Ri(t, s, a, o) {
    s.child = t === null ? Jm(s, null, a, o) : uo(s, t.child, a, o);
  }
  function Qb(t, s, a, o, m) {
    a = a.render;
    var f = s.ref;
    if ("ref" in o) {
      var R = {};
      for (var V in o) V !== "ref" && (R[V] = o[V]);
    } else R = o;
    return (
      vr(s),
      (o = Zx(t, s, a, R, f, m)),
      (V = Ex()),
      t !== null && !oi
        ? (Px(t, s, m), Jr(t, s, m))
        : (dn && V && wd(s), (s.flags |= 1), Ri(t, s, o, m), s.child)
    );
  }
  function Vb(t, s, a, o, m) {
    if (t === null) {
      var f = a.type;
      return typeof f == "function" && !Hr(f) && f.defaultProps === void 0 && a.compare === null
        ? ((s.tag = 15), (s.type = f), Kb(t, s, f, o, m))
        : ((t = lo(a.type, null, o, s, s.mode, m)), (t.ref = s.ref), (t.return = s), (s.child = t));
    }
    if (((f = t.child), !rj(t, m))) {
      var R = f.memoizedProps;
      if (((a = a.compare), (a = a !== null ? a : Va), a(R, o) && t.ref === s.ref))
        return Jr(t, s, m);
    }
    return ((s.flags |= 1), (t = da(f, o)), (t.ref = s.ref), (t.return = s), (s.child = t));
  }
  function Kb(t, s, a, o, m) {
    if (t !== null) {
      var f = t.memoizedProps;
      if (Va(f, o) && t.ref === s.ref)
        if (((oi = !1), (s.pendingProps = o = f), rj(t, m))) (t.flags & 131072) !== 0 && (oi = !0);
        else return ((s.lanes = t.lanes), Jr(t, s, m));
    }
    return ej(t, s, a, o, m);
  }
  function Jb(t, s, a, o) {
    var m = o.children,
      f = t !== null ? t.memoizedState : null;
    if (
      (t === null &&
        s.stateNode === null &&
        (s.stateNode = {
          _visibility: 1,
          _pendingMarkers: null,
          _retryCache: null,
          _transitions: null,
        }),
      o.mode === "hidden")
    ) {
      if ((s.flags & 128) !== 0) {
        if (((f = f !== null ? f.baseLanes | a : a), t !== null)) {
          for (o = s.child = t.child, m = 0; o !== null; )
            (m = m | o.lanes | o.childLanes), (o = o.sibling);
          o = m & ~f;
        } else (o = 0), (s.child = null);
        return qb(t, s, f, a, o);
      }
      if ((a & 536870912) !== 0)
        (s.memoizedState = { baseLanes: 0, cachePool: null }),
          t !== null && Hu(s, f !== null ? f.cachePool : null),
          f !== null ? $m(s, f) : Dx(),
          _m(s);
      else return ((o = s.lanes = 536870912), qb(t, s, f !== null ? f.baseLanes | a : a, a, o));
    } else
      f !== null
        ? (Hu(s, f.cachePool), $m(s, f), Ic(), (s.memoizedState = null))
        : (t !== null && Hu(s, null), Dx(), Ic());
    return (Ri(t, s, m, a), s.child);
  }
  function Fd(t, s) {
    return (
      (t !== null && t.tag === 22) ||
        s.stateNode !== null ||
        (s.stateNode = {
          _visibility: 1,
          _pendingMarkers: null,
          _retryCache: null,
          _transitions: null,
        }),
      s.sibling
    );
  }
  function qb(t, s, a, o, m) {
    var f = Sx();
    return (
      (f = f === null ? null : { parent: zl._currentValue, pool: f }),
      (s.memoizedState = { baseLanes: a, cachePool: f }),
      t !== null && Hu(s, null),
      Dx(),
      _m(s),
      t !== null && Qr(t, s, o, !0),
      (s.childLanes = m),
      null
    );
  }
  function sh(t, s) {
    return (
      (s = lh({ mode: s.mode, children: s.children }, t.mode)),
      (s.ref = t.ref),
      (t.child = s),
      (s.return = t),
      s
    );
  }
  function Xb(t, s, a) {
    return (
      uo(s, t.child, null, a),
      (t = sh(s, s.pendingProps)),
      (t.flags |= 2),
      Ta(s),
      (s.memoizedState = null),
      t
    );
  }
  function Z1(t, s, a) {
    var o = s.pendingProps,
      m = (s.flags & 128) !== 0;
    if (((s.flags &= -129), t === null)) {
      if (dn) {
        if (o.mode === "hidden") return ((t = sh(s, o)), (s.lanes = 536870912), Fd(null, t));
        if (
          (zx(s),
          (t = ul)
            ? ((t = df(t, qi)),
              (t = t !== null && t.data === "&" ? t : null),
              t !== null &&
                ((s.memoizedState = {
                  dehydrated: t,
                  treeContext: br !== null ? { id: Ma, overflow: Aa } : null,
                  retryLane: 536870912,
                  hydrationErrors: null,
                }),
                (a = dl(t)),
                (a.return = s),
                (s.child = a),
                (vi = s),
                (ul = null)))
            : (t = null),
          t === null)
        )
          throw fr(s);
        return ((s.lanes = 536870912), null);
      }
      return sh(s, o);
    }
    var f = t.memoizedState;
    if (f !== null) {
      var R = f.dehydrated;
      if ((zx(s), m))
        if (s.flags & 256) (s.flags &= -257), (s = Xb(t, s, a));
        else if (s.memoizedState !== null) (s.child = t.child), (s.flags |= 128), (s = null);
        else throw Error(c(558));
      else if ((oi || Qr(t, s, a, !1), (m = (a & t.childLanes) !== 0), oi || m)) {
        if (((o = hl), o !== null && ((R = Vs(o, a)), R !== 0 && R !== f.retryLane)))
          throw ((f.retryLane = R), mr(t, R), ba(o, t, R), _x);
        xh(), (s = Xb(t, s, a));
      } else
        (t = f.treeContext),
          (ul = Ga(R.nextSibling)),
          (vi = s),
          (dn = !0),
          (gr = null),
          (qi = !1),
          t !== null && Bu(s, t),
          (s = sh(s, o)),
          (s.flags |= 4096);
      return s;
    }
    return (
      (t = da(t.child, { mode: o.mode, children: o.children })),
      (t.ref = s.ref),
      (s.child = t),
      (t.return = s),
      t
    );
  }
  function nh(t, s) {
    var a = s.ref;
    if (a === null) t !== null && t.ref !== null && (s.flags |= 4194816);
    else {
      if (typeof a != "function" && typeof a != "object") throw Error(c(284));
      (t === null || t.ref !== a) && (s.flags |= 4194816);
    }
  }
  function ej(t, s, a, o, m) {
    return (
      vr(s),
      (a = Zx(t, s, a, o, void 0, m)),
      (o = Ex()),
      t !== null && !oi
        ? (Px(t, s, m), Jr(t, s, m))
        : (dn && o && wd(s), (s.flags |= 1), Ri(t, s, a, m), s.child)
    );
  }
  function $b(t, s, a, o, m, f) {
    return (
      vr(s),
      (s.updateQueue = null),
      (a = tb(s, o, a, m)),
      eb(t),
      (o = Ex()),
      t !== null && !oi
        ? (Px(t, s, f), Jr(t, s, f))
        : (dn && o && wd(s), (s.flags |= 1), Ri(t, s, a, f), s.child)
    );
  }
  function _b(t, s, a, o, m) {
    if ((vr(s), s.stateNode === null)) {
      var f = xc,
        R = a.contextType;
      typeof R == "object" && R !== null && (f = P(R)),
        (f = new a(o, f)),
        (s.memoizedState = f.state !== null && f.state !== void 0 ? f.state : null),
        (f.updater = Xx),
        (s.stateNode = f),
        (f._reactInternals = s),
        (f = s.stateNode),
        (f.props = o),
        (f.state = s.memoizedState),
        (f.refs = {}),
        Nx(s),
        (R = a.contextType),
        (f.context = typeof R == "object" && R !== null ? P(R) : xc),
        (f.state = s.memoizedState),
        (R = a.getDerivedStateFromProps),
        typeof R == "function" && (qx(s, a, R, o), (f.state = s.memoizedState)),
        typeof a.getDerivedStateFromProps == "function" ||
          typeof f.getSnapshotBeforeUpdate == "function" ||
          (typeof f.UNSAFE_componentWillMount != "function" &&
            typeof f.componentWillMount != "function") ||
          ((R = f.state),
          typeof f.componentWillMount == "function" && f.componentWillMount(),
          typeof f.UNSAFE_componentWillMount == "function" && f.UNSAFE_componentWillMount(),
          R !== f.state && Xx.enqueueReplaceState(f, f.state, null),
          Ld(s, o, f, m),
          Od(),
          (f.state = s.memoizedState)),
        typeof f.componentDidMount == "function" && (s.flags |= 4194308),
        (o = !0);
    } else if (t === null) {
      f = s.stateNode;
      var V = s.memoizedProps,
        ue = xo(a, V);
      f.props = ue;
      var we = f.context,
        Ve = a.contextType;
      (R = xc), typeof Ve == "object" && Ve !== null && (R = P(Ve));
      var $e = a.getDerivedStateFromProps;
      (Ve = typeof $e == "function" || typeof f.getSnapshotBeforeUpdate == "function"),
        (V = s.pendingProps !== V),
        Ve ||
          (typeof f.UNSAFE_componentWillReceiveProps != "function" &&
            typeof f.componentWillReceiveProps != "function") ||
          ((V || we !== R) && Lb(s, f, o, R)),
        (gc = !1);
      var Te = s.memoizedState;
      (f.state = Te),
        Ld(s, o, f, m),
        Od(),
        (we = s.memoizedState),
        V || Te !== we || gc
          ? (typeof $e == "function" && (qx(s, a, $e, o), (we = s.memoizedState)),
            (ue = gc || Ob(s, a, ue, o, Te, we, R))
              ? (Ve ||
                  (typeof f.UNSAFE_componentWillMount != "function" &&
                    typeof f.componentWillMount != "function") ||
                  (typeof f.componentWillMount == "function" && f.componentWillMount(),
                  typeof f.UNSAFE_componentWillMount == "function" &&
                    f.UNSAFE_componentWillMount()),
                typeof f.componentDidMount == "function" && (s.flags |= 4194308))
              : (typeof f.componentDidMount == "function" && (s.flags |= 4194308),
                (s.memoizedProps = o),
                (s.memoizedState = we)),
            (f.props = o),
            (f.state = we),
            (f.context = R),
            (o = ue))
          : (typeof f.componentDidMount == "function" && (s.flags |= 4194308), (o = !1));
    } else {
      (f = s.stateNode),
        wx(t, s),
        (R = s.memoizedProps),
        (Ve = xo(a, R)),
        (f.props = Ve),
        ($e = s.pendingProps),
        (Te = f.context),
        (we = a.contextType),
        (ue = xc),
        typeof we == "object" && we !== null && (ue = P(we)),
        (V = a.getDerivedStateFromProps),
        (we = typeof V == "function" || typeof f.getSnapshotBeforeUpdate == "function") ||
          (typeof f.UNSAFE_componentWillReceiveProps != "function" &&
            typeof f.componentWillReceiveProps != "function") ||
          ((R !== $e || Te !== ue) && Lb(s, f, o, ue)),
        (gc = !1),
        (Te = s.memoizedState),
        (f.state = Te),
        Ld(s, o, f, m),
        Od();
      var Oe = s.memoizedState;
      R !== $e || Te !== Oe || gc || (t !== null && t.dependencies !== null && ao(t.dependencies))
        ? (typeof V == "function" && (qx(s, a, V, o), (Oe = s.memoizedState)),
          (Ve =
            gc ||
            Ob(s, a, Ve, o, Te, Oe, ue) ||
            (t !== null && t.dependencies !== null && ao(t.dependencies)))
            ? (we ||
                (typeof f.UNSAFE_componentWillUpdate != "function" &&
                  typeof f.componentWillUpdate != "function") ||
                (typeof f.componentWillUpdate == "function" && f.componentWillUpdate(o, Oe, ue),
                typeof f.UNSAFE_componentWillUpdate == "function" &&
                  f.UNSAFE_componentWillUpdate(o, Oe, ue)),
              typeof f.componentDidUpdate == "function" && (s.flags |= 4),
              typeof f.getSnapshotBeforeUpdate == "function" && (s.flags |= 1024))
            : (typeof f.componentDidUpdate != "function" ||
                (R === t.memoizedProps && Te === t.memoizedState) ||
                (s.flags |= 4),
              typeof f.getSnapshotBeforeUpdate != "function" ||
                (R === t.memoizedProps && Te === t.memoizedState) ||
                (s.flags |= 1024),
              (s.memoizedProps = o),
              (s.memoizedState = Oe)),
          (f.props = o),
          (f.state = Oe),
          (f.context = ue),
          (o = Ve))
        : (typeof f.componentDidUpdate != "function" ||
            (R === t.memoizedProps && Te === t.memoizedState) ||
            (s.flags |= 4),
          typeof f.getSnapshotBeforeUpdate != "function" ||
            (R === t.memoizedProps && Te === t.memoizedState) ||
            (s.flags |= 1024),
          (o = !1));
    }
    return (
      (f = o),
      nh(t, s),
      (o = (s.flags & 128) !== 0),
      f || o
        ? ((f = s.stateNode),
          (a = o && typeof a.getDerivedStateFromError != "function" ? null : f.render()),
          (s.flags |= 1),
          t !== null && o
            ? ((s.child = uo(s, t.child, null, m)), (s.child = uo(s, null, a, m)))
            : Ri(t, s, a, m),
          (s.memoizedState = f.state),
          (t = s.child))
        : (t = Jr(t, s, m)),
      t
    );
  }
  function eg(t, s, a, o) {
    return (Fr(), (s.flags |= 256), Ri(t, s, a, o), s.child);
  }
  var tj = { dehydrated: null, treeContext: null, retryLane: 0, hydrationErrors: null };
  function sj(t) {
    return { baseLanes: t, cachePool: Wm() };
  }
  function nj(t, s, a) {
    return ((t = t !== null ? t.childLanes & ~a : 0), s && (t |= Ra), t);
  }
  function tg(t, s, a) {
    var o = s.pendingProps,
      m = !1,
      f = (s.flags & 128) !== 0,
      R;
    if (
      ((R = f) || (R = t !== null && t.memoizedState === null ? !1 : (ei.current & 2) !== 0),
      R && ((m = !0), (s.flags &= -129)),
      (R = (s.flags & 32) !== 0),
      (s.flags &= -33),
      t === null)
    ) {
      if (dn) {
        if (
          (m ? vc(s) : Ic(),
          (t = ul)
            ? ((t = df(t, qi)),
              (t = t !== null && t.data !== "&" ? t : null),
              t !== null &&
                ((s.memoizedState = {
                  dehydrated: t,
                  treeContext: br !== null ? { id: Ma, overflow: Aa } : null,
                  retryLane: 536870912,
                  hydrationErrors: null,
                }),
                (a = dl(t)),
                (a.return = s),
                (s.child = a),
                (vi = s),
                (ul = null)))
            : (t = null),
          t === null)
        )
          throw fr(s);
        return (Lj(t) ? (s.lanes = 32) : (s.lanes = 536870912), null);
      }
      var V = o.children;
      return (
        (o = o.fallback),
        m
          ? (Ic(),
            (m = s.mode),
            (V = lh({ mode: "hidden", children: V }, m)),
            (o = bs(o, m, a, null)),
            (V.return = s),
            (o.return = s),
            (V.sibling = o),
            (s.child = V),
            (o = s.child),
            (o.memoizedState = sj(a)),
            (o.childLanes = nj(t, R, a)),
            (s.memoizedState = tj),
            Fd(null, o))
          : (vc(s), lj(s, V))
      );
    }
    var ue = t.memoizedState;
    if (ue !== null && ((V = ue.dehydrated), V !== null)) {
      if (f)
        s.flags & 256
          ? (vc(s), (s.flags &= -257), (s = ij(t, s, a)))
          : s.memoizedState !== null
            ? (Ic(), (s.child = t.child), (s.flags |= 128), (s = null))
            : (Ic(),
              (V = o.fallback),
              (m = s.mode),
              (o = lh({ mode: "visible", children: o.children }, m)),
              (V = bs(V, m, a, null)),
              (V.flags |= 2),
              (o.return = s),
              (V.return = s),
              (o.sibling = V),
              (s.child = o),
              uo(s, t.child, null, a),
              (o = s.child),
              (o.memoizedState = sj(a)),
              (o.childLanes = nj(t, R, a)),
              (s.memoizedState = tj),
              (s = Fd(null, o)));
      else if ((vc(s), Lj(V))) {
        if (((R = V.nextSibling && V.nextSibling.dataset), R)) var we = R.dgst;
        (R = we),
          (o = Error(c(419))),
          (o.stack = ""),
          (o.digest = R),
          bc({ value: o, source: null, stack: null }),
          (s = ij(t, s, a));
      } else if ((oi || Qr(t, s, a, !1), (R = (a & t.childLanes) !== 0), oi || R)) {
        if (((R = hl), R !== null && ((o = Vs(R, a)), o !== 0 && o !== ue.retryLane)))
          throw ((ue.retryLane = o), mr(t, o), ba(R, t, o), _x);
        Oj(V) || xh(), (s = ij(t, s, a));
      } else
        Oj(V)
          ? ((s.flags |= 192), (s.child = t.child), (s = null))
          : ((t = ue.treeContext),
            (ul = Ga(V.nextSibling)),
            (vi = s),
            (dn = !0),
            (gr = null),
            (qi = !1),
            t !== null && Bu(s, t),
            (s = lj(s, o.children)),
            (s.flags |= 4096));
      return s;
    }
    return m
      ? (Ic(),
        (V = o.fallback),
        (m = s.mode),
        (ue = t.child),
        (we = ue.sibling),
        (o = da(ue, { mode: "hidden", children: o.children })),
        (o.subtreeFlags = ue.subtreeFlags & 65011712),
        we !== null ? (V = da(we, V)) : ((V = bs(V, m, a, null)), (V.flags |= 2)),
        (V.return = s),
        (o.return = s),
        (o.sibling = V),
        (s.child = o),
        Fd(null, o),
        (o = s.child),
        (V = t.child.memoizedState),
        V === null
          ? (V = sj(a))
          : ((m = V.cachePool),
            m !== null
              ? ((ue = zl._currentValue), (m = m.parent !== ue ? { parent: ue, pool: ue } : m))
              : (m = Wm()),
            (V = { baseLanes: V.baseLanes | a, cachePool: m })),
        (o.memoizedState = V),
        (o.childLanes = nj(t, R, a)),
        (s.memoizedState = tj),
        Fd(t.child, o))
      : (vc(s),
        (a = t.child),
        (t = a.sibling),
        (a = da(a, { mode: "visible", children: o.children })),
        (a.return = s),
        (a.sibling = null),
        t !== null &&
          ((R = s.deletions), R === null ? ((s.deletions = [t]), (s.flags |= 16)) : R.push(t)),
        (s.child = a),
        (s.memoizedState = null),
        a);
  }
  function lj(t, s) {
    return ((s = lh({ mode: "visible", children: s }, t.mode)), (s.return = t), (t.child = s));
  }
  function lh(t, s) {
    return ((t = ms(22, t, null, s)), (t.lanes = 0), t);
  }
  function ij(t, s, a) {
    return (
      uo(s, t.child, null, a),
      (t = lj(s, s.pendingProps.children)),
      (t.flags |= 2),
      (s.memoizedState = null),
      t
    );
  }
  function sg(t, s, a) {
    t.lanes |= s;
    var o = t.alternate;
    o !== null && (o.lanes |= s), Td(t.return, s, a);
  }
  function aj(t, s, a, o, m, f) {
    var R = t.memoizedState;
    R === null
      ? (t.memoizedState = {
          isBackwards: s,
          rendering: null,
          renderingStartTime: 0,
          last: o,
          tail: a,
          tailMode: m,
          treeForkCount: f,
        })
      : ((R.isBackwards = s),
        (R.rendering = null),
        (R.renderingStartTime = 0),
        (R.last = o),
        (R.tail = a),
        (R.tailMode = m),
        (R.treeForkCount = f));
  }
  function ng(t, s, a) {
    var o = s.pendingProps,
      m = o.revealOrder,
      f = o.tail;
    o = o.children;
    var R = ei.current,
      V = (R & 2) !== 0;
    if (
      (V ? ((R = (R & 1) | 2), (s.flags |= 128)) : (R &= 1),
      ie(ei, R),
      Ri(t, s, o, a),
      (o = dn ? pc : 0),
      !V && t !== null && (t.flags & 128) !== 0)
    )
      e: for (t = s.child; t !== null; ) {
        if (t.tag === 13) t.memoizedState !== null && sg(t, a, s);
        else if (t.tag === 19) sg(t, a, s);
        else if (t.child !== null) {
          (t.child.return = t), (t = t.child);
          continue;
        }
        if (t === s) break e;
        for (; t.sibling === null; ) {
          if (t.return === null || t.return === s) break e;
          t = t.return;
        }
        (t.sibling.return = t.return), (t = t.sibling);
      }
    switch (m) {
      case "forwards":
        for (a = s.child, m = null; a !== null; )
          (t = a.alternate), t !== null && Qu(t) === null && (m = a), (a = a.sibling);
        (a = m),
          a === null ? ((m = s.child), (s.child = null)) : ((m = a.sibling), (a.sibling = null)),
          aj(s, !1, m, a, f, o);
        break;
      case "backwards":
      case "unstable_legacy-backwards":
        for (a = null, m = s.child, s.child = null; m !== null; ) {
          if (((t = m.alternate), t !== null && Qu(t) === null)) {
            s.child = m;
            break;
          }
          (t = m.sibling), (m.sibling = a), (a = m), (m = t);
        }
        aj(s, !0, a, null, f, o);
        break;
      case "together":
        aj(s, !1, null, null, void 0, o);
        break;
      default:
        s.memoizedState = null;
    }
    return s.child;
  }
  function Jr(t, s, a) {
    if (
      (t !== null && (s.dependencies = t.dependencies), (kc |= s.lanes), (a & s.childLanes) === 0)
    )
      if (t !== null) {
        if ((Qr(t, s, a, !1), (a & s.childLanes) === 0)) return null;
      } else return null;
    if (t !== null && s.child !== t.child) throw Error(c(153));
    if (s.child !== null) {
      for (t = s.child, a = da(t, t.pendingProps), s.child = a, a.return = s; t.sibling !== null; )
        (t = t.sibling), (a = a.sibling = da(t, t.pendingProps)), (a.return = s);
      a.sibling = null;
    }
    return s.child;
  }
  function rj(t, s) {
    return (t.lanes & s) !== 0 ? !0 : ((t = t.dependencies), !!(t !== null && ao(t)));
  }
  function E1(t, s, a) {
    switch (s.tag) {
      case 3:
        Be(s, s.stateNode.containerInfo), yr(s, zl, t.memoizedState.cache), Fr();
        break;
      case 27:
      case 5:
        Xe(s);
        break;
      case 4:
        Be(s, s.stateNode.containerInfo);
        break;
      case 10:
        yr(s, s.type, s.memoizedProps.value);
        break;
      case 31:
        if (s.memoizedState !== null) return ((s.flags |= 128), zx(s), null);
        break;
      case 13:
        var o = s.memoizedState;
        if (o !== null)
          return o.dehydrated !== null
            ? (vc(s), (s.flags |= 128), null)
            : (a & s.child.childLanes) !== 0
              ? tg(t, s, a)
              : (vc(s), (t = Jr(t, s, a)), t !== null ? t.sibling : null);
        vc(s);
        break;
      case 19:
        var m = (t.flags & 128) !== 0;
        if (
          ((o = (a & s.childLanes) !== 0),
          o || (Qr(t, s, a, !1), (o = (a & s.childLanes) !== 0)),
          m)
        ) {
          if (o) return ng(t, s, a);
          s.flags |= 128;
        }
        if (
          ((m = s.memoizedState),
          m !== null && ((m.rendering = null), (m.tail = null), (m.lastEffect = null)),
          ie(ei, ei.current),
          o)
        )
          break;
        return null;
      case 22:
        return ((s.lanes = 0), Jb(t, s, a, s.pendingProps));
      case 24:
        yr(s, zl, t.memoizedState.cache);
    }
    return Jr(t, s, a);
  }
  function lg(t, s, a) {
    if (t !== null)
      if (t.memoizedProps !== s.pendingProps) oi = !0;
      else {
        if (!rj(t, a) && (s.flags & 128) === 0) return ((oi = !1), E1(t, s, a));
        oi = (t.flags & 131072) !== 0;
      }
    else (oi = !1), dn && (s.flags & 1048576) !== 0 && Pu(s, pc, s.index);
    switch (((s.lanes = 0), s.tag)) {
      case 16:
        e: {
          var o = s.pendingProps;
          if (((t = co(s.elementType)), (s.type = t), typeof t == "function"))
            Hr(t)
              ? ((o = xo(t, o)), (s.tag = 1), (s = _b(null, s, t, o, a)))
              : ((s.tag = 0), (s = ej(null, s, t, o, a)));
          else {
            if (t != null) {
              var m = t.$$typeof;
              if (m === D) {
                (s.tag = 11), (s = Qb(null, s, t, o, a));
                break e;
              } else if (m === U) {
                (s.tag = 14), (s = Vb(null, s, t, o, a));
                break e;
              }
            }
            throw ((s = F(t) || t), Error(c(306, s, "")));
          }
        }
        return s;
      case 0:
        return ej(t, s, s.type, s.pendingProps, a);
      case 1:
        return ((o = s.type), (m = xo(o, s.pendingProps)), _b(t, s, o, m, a));
      case 3:
        e: {
          if ((Be(s, s.stateNode.containerInfo), t === null)) throw Error(c(387));
          o = s.pendingProps;
          var f = s.memoizedState;
          (m = f.element), wx(t, s), Ld(s, o, null, a);
          var R = s.memoizedState;
          if (
            ((o = R.cache),
            yr(s, zl, o),
            o !== f.cache && zd(s, [zl], a, !0),
            Od(),
            (o = R.element),
            f.isDehydrated)
          )
            if (
              ((f = { element: o, isDehydrated: !1, cache: R.cache }),
              (s.updateQueue.baseState = f),
              (s.memoizedState = f),
              s.flags & 256)
            ) {
              s = eg(t, s, o, a);
              break e;
            } else if (o !== m) {
              (m = Ji(Error(c(424)), s)), bc(m), (s = eg(t, s, o, a));
              break e;
            } else {
              switch (((t = s.stateNode.containerInfo), t.nodeType)) {
                case 9:
                  t = t.body;
                  break;
                default:
                  t = t.nodeName === "HTML" ? t.ownerDocument.body : t;
              }
              for (
                ul = Ga(t.firstChild),
                  vi = s,
                  dn = !0,
                  gr = null,
                  qi = !0,
                  a = Jm(s, null, o, a),
                  s.child = a;
                a;
              )
                (a.flags = (a.flags & -3) | 4096), (a = a.sibling);
            }
          else {
            if ((Fr(), o === m)) {
              s = Jr(t, s, a);
              break e;
            }
            Ri(t, s, o, a);
          }
          s = s.child;
        }
        return s;
      case 26:
        return (
          nh(t, s),
          t === null
            ? (a = mf(s.type, null, s.pendingProps, null))
              ? (s.memoizedState = a)
              : dn ||
                ((a = s.type),
                (t = s.pendingProps),
                (o = yh(re.current).createElement(a)),
                (o[_t] = s),
                (o[es] = t),
                Zi(o, a, t),
                Ot(o),
                (s.stateNode = o))
            : (s.memoizedState = mf(s.type, t.memoizedProps, s.pendingProps, t.memoizedState)),
          null
        );
      case 27:
        return (
          Xe(s),
          t === null &&
            dn &&
            ((o = s.stateNode = xf(s.type, s.pendingProps, re.current)),
            (vi = s),
            (qi = !0),
            (m = ul),
            Dc(s.type) ? ((Hj = m), (ul = Ga(o.firstChild))) : (ul = m)),
          Ri(t, s, s.pendingProps.children, a),
          nh(t, s),
          t === null && (s.flags |= 4194304),
          s.child
        );
      case 5:
        return (
          t === null &&
            dn &&
            ((m = o = ul) &&
              ((o = uS(o, s.type, s.pendingProps, qi)),
              o !== null
                ? ((s.stateNode = o), (vi = s), (ul = Ga(o.firstChild)), (qi = !1), (m = !0))
                : (m = !1)),
            m || fr(s)),
          Xe(s),
          (m = s.type),
          (f = s.pendingProps),
          (R = t !== null ? t.memoizedProps : null),
          (o = f.children),
          Ej(m, f) ? (o = null) : R !== null && Ej(m, R) && (s.flags |= 32),
          s.memoizedState !== null && ((m = Zx(t, s, N1, null, null, a)), (iu._currentValue = m)),
          nh(t, s),
          Ri(t, s, o, a),
          s.child
        );
      case 6:
        return (
          t === null &&
            dn &&
            ((t = a = ul) &&
              ((a = hS(a, s.pendingProps, qi)),
              a !== null ? ((s.stateNode = a), (vi = s), (ul = null), (t = !0)) : (t = !1)),
            t || fr(s)),
          null
        );
      case 13:
        return tg(t, s, a);
      case 4:
        return (
          Be(s, s.stateNode.containerInfo),
          (o = s.pendingProps),
          t === null ? (s.child = uo(s, null, o, a)) : Ri(t, s, o, a),
          s.child
        );
      case 11:
        return Qb(t, s, s.type, s.pendingProps, a);
      case 7:
        return (Ri(t, s, s.pendingProps, a), s.child);
      case 8:
        return (Ri(t, s, s.pendingProps.children, a), s.child);
      case 12:
        return (Ri(t, s, s.pendingProps.children, a), s.child);
      case 10:
        return ((o = s.pendingProps), yr(s, s.type, o.value), Ri(t, s, o.children, a), s.child);
      case 9:
        return (
          (m = s.type._context),
          (o = s.pendingProps.children),
          vr(s),
          (m = P(m)),
          (o = o(m)),
          (s.flags |= 1),
          Ri(t, s, o, a),
          s.child
        );
      case 14:
        return Vb(t, s, s.type, s.pendingProps, a);
      case 15:
        return Kb(t, s, s.type, s.pendingProps, a);
      case 19:
        return ng(t, s, a);
      case 31:
        return Z1(t, s, a);
      case 22:
        return Jb(t, s, a, s.pendingProps);
      case 24:
        return (
          vr(s),
          (o = P(zl)),
          t === null
            ? ((m = Sx()),
              m === null &&
                ((m = hl),
                (f = Ix()),
                (m.pooledCache = f),
                f.refCount++,
                f !== null && (m.pooledCacheLanes |= a),
                (m = f)),
              (s.memoizedState = { parent: o, cache: m }),
              Nx(s),
              yr(s, zl, m))
            : ((t.lanes & a) !== 0 && (wx(t, s), Ld(s, null, null, a), Od()),
              (m = t.memoizedState),
              (f = s.memoizedState),
              m.parent !== o
                ? ((m = { parent: o, cache: o }),
                  (s.memoizedState = m),
                  s.lanes === 0 && (s.memoizedState = s.updateQueue.baseState = m),
                  yr(s, zl, o))
                : ((o = f.cache), yr(s, zl, o), o !== m.cache && zd(s, [zl], a, !0))),
          Ri(t, s, s.pendingProps.children, a),
          s.child
        );
      case 29:
        throw s.pendingProps;
    }
    throw Error(c(156, s.tag));
  }
  function qr(t) {
    t.flags |= 4;
  }
  function cj(t, s, a, o, m) {
    if (((s = (t.mode & 32) !== 0) && (s = !1), s)) {
      if (((t.flags |= 16777216), (m & 335544128) === m))
        if (t.stateNode.complete) t.flags |= 8192;
        else if (Tg()) t.flags |= 8192;
        else throw ((oo = Yu), kx);
    } else t.flags &= -16777217;
  }
  function ig(t, s) {
    if (s.type !== "stylesheet" || (s.state.loading & 4) !== 0) t.flags &= -16777217;
    else if (((t.flags |= 16777216), !vf(s)))
      if (Tg()) t.flags |= 8192;
      else throw ((oo = Yu), kx);
  }
  function ih(t, s) {
    s !== null && (t.flags |= 4),
      t.flags & 16384 && ((s = t.tag !== 22 ? dt() : 536870912), (t.lanes |= s), (Jo |= s));
  }
  function Ud(t, s) {
    if (!dn)
      switch (t.tailMode) {
        case "hidden":
          s = t.tail;
          for (var a = null; s !== null; ) s.alternate !== null && (a = s), (s = s.sibling);
          a === null ? (t.tail = null) : (a.sibling = null);
          break;
        case "collapsed":
          a = t.tail;
          for (var o = null; a !== null; ) a.alternate !== null && (o = a), (a = a.sibling);
          o === null
            ? s || t.tail === null
              ? (t.tail = null)
              : (t.tail.sibling = null)
            : (o.sibling = null);
      }
  }
  function vl(t) {
    var s = t.alternate !== null && t.alternate.child === t.child,
      a = 0,
      o = 0;
    if (s)
      for (var m = t.child; m !== null; )
        (a |= m.lanes | m.childLanes),
          (o |= m.subtreeFlags & 65011712),
          (o |= m.flags & 65011712),
          (m.return = t),
          (m = m.sibling);
    else
      for (m = t.child; m !== null; )
        (a |= m.lanes | m.childLanes),
          (o |= m.subtreeFlags),
          (o |= m.flags),
          (m.return = t),
          (m = m.sibling);
    return ((t.subtreeFlags |= o), (t.childLanes = a), s);
  }
  function P1(t, s, a) {
    var o = s.pendingProps;
    switch ((Md(s), s.tag)) {
      case 16:
      case 15:
      case 0:
      case 11:
      case 7:
      case 8:
      case 12:
      case 9:
      case 14:
        return (vl(s), null);
      case 1:
        return (vl(s), null);
      case 3:
        return (
          (a = s.stateNode),
          (o = null),
          t !== null && (o = t.memoizedState.cache),
          s.memoizedState.cache !== o && (s.flags |= 2048),
          _a(zl),
          Ke(),
          a.pendingContext && ((a.context = a.pendingContext), (a.pendingContext = null)),
          (t === null || t.child === null) &&
            (mc(s)
              ? qr(s)
              : t === null ||
                (t.memoizedState.isDehydrated && (s.flags & 256) === 0) ||
                ((s.flags |= 1024), Dd())),
          vl(s),
          null
        );
      case 26:
        var m = s.type,
          f = s.memoizedState;
        return (
          t === null
            ? (qr(s), f !== null ? (vl(s), ig(s, f)) : (vl(s), cj(s, m, null, o, a)))
            : f
              ? f !== t.memoizedState
                ? (qr(s), vl(s), ig(s, f))
                : (vl(s), (s.flags &= -16777217))
              : ((t = t.memoizedProps), t !== o && qr(s), vl(s), cj(s, m, t, o, a)),
          null
        );
      case 27:
        if ((Ge(s), (a = re.current), (m = s.type), t !== null && s.stateNode != null))
          t.memoizedProps !== o && qr(s);
        else {
          if (!o) {
            if (s.stateNode === null) throw Error(c(166));
            return (vl(s), null);
          }
          (t = E.current), mc(s) ? Ou(s) : ((t = xf(m, o, a)), (s.stateNode = t), qr(s));
        }
        return (vl(s), null);
      case 5:
        if ((Ge(s), (m = s.type), t !== null && s.stateNode != null))
          t.memoizedProps !== o && qr(s);
        else {
          if (!o) {
            if (s.stateNode === null) throw Error(c(166));
            return (vl(s), null);
          }
          if (((f = E.current), mc(s))) Ou(s);
          else {
            var R = yh(re.current);
            switch (f) {
              case 1:
                f = R.createElementNS("http://www.w3.org/2000/svg", m);
                break;
              case 2:
                f = R.createElementNS("http://www.w3.org/1998/Math/MathML", m);
                break;
              default:
                switch (m) {
                  case "svg":
                    f = R.createElementNS("http://www.w3.org/2000/svg", m);
                    break;
                  case "math":
                    f = R.createElementNS("http://www.w3.org/1998/Math/MathML", m);
                    break;
                  case "script":
                    (f = R.createElement("div")),
                      (f.innerHTML = "<script><\/script>"),
                      (f = f.removeChild(f.firstChild));
                    break;
                  case "select":
                    (f =
                      typeof o.is == "string"
                        ? R.createElement("select", { is: o.is })
                        : R.createElement("select")),
                      o.multiple ? (f.multiple = !0) : o.size && (f.size = o.size);
                    break;
                  default:
                    f =
                      typeof o.is == "string"
                        ? R.createElement(m, { is: o.is })
                        : R.createElement(m);
                }
            }
            (f[_t] = s), (f[es] = o);
            e: for (R = s.child; R !== null; ) {
              if (R.tag === 5 || R.tag === 6) f.appendChild(R.stateNode);
              else if (R.tag !== 4 && R.tag !== 27 && R.child !== null) {
                (R.child.return = R), (R = R.child);
                continue;
              }
              if (R === s) break e;
              for (; R.sibling === null; ) {
                if (R.return === null || R.return === s) break e;
                R = R.return;
              }
              (R.sibling.return = R.return), (R = R.sibling);
            }
            s.stateNode = f;
            e: switch ((Zi(f, m, o), m)) {
              case "button":
              case "input":
              case "select":
              case "textarea":
                o = !!o.autoFocus;
                break e;
              case "img":
                o = !0;
                break e;
              default:
                o = !1;
            }
            o && qr(s);
          }
        }
        return (vl(s), cj(s, s.type, t === null ? null : t.memoizedProps, s.pendingProps, a), null);
      case 6:
        if (t && s.stateNode != null) t.memoizedProps !== o && qr(s);
        else {
          if (typeof o != "string" && s.stateNode === null) throw Error(c(166));
          if (((t = re.current), mc(s))) {
            if (((t = s.stateNode), (a = s.memoizedProps), (o = null), (m = vi), m !== null))
              switch (m.tag) {
                case 27:
                case 5:
                  o = m.memoizedProps;
              }
            (t[_t] = s),
              (t = !!(
                t.nodeValue === a ||
                (o !== null && o.suppressHydrationWarning === !0) ||
                tf(t.nodeValue, a)
              )),
              t || fr(s, !0);
          } else (t = yh(t).createTextNode(o)), (t[_t] = s), (s.stateNode = t);
        }
        return (vl(s), null);
      case 31:
        if (((a = s.memoizedState), t === null || t.memoizedState !== null)) {
          if (((o = mc(s)), a !== null)) {
            if (t === null) {
              if (!o) throw Error(c(318));
              if (((t = s.memoizedState), (t = t !== null ? t.dehydrated : null), !t))
                throw Error(c(557));
              t[_t] = s;
            } else Fr(), (s.flags & 128) === 0 && (s.memoizedState = null), (s.flags |= 4);
            vl(s), (t = !1);
          } else
            (a = Dd()),
              t !== null && t.memoizedState !== null && (t.memoizedState.hydrationErrors = a),
              (t = !0);
          if (!t) return s.flags & 256 ? (Ta(s), s) : (Ta(s), null);
          if ((s.flags & 128) !== 0) throw Error(c(558));
        }
        return (vl(s), null);
      case 13:
        if (
          ((o = s.memoizedState),
          t === null || (t.memoizedState !== null && t.memoizedState.dehydrated !== null))
        ) {
          if (((m = mc(s)), o !== null && o.dehydrated !== null)) {
            if (t === null) {
              if (!m) throw Error(c(318));
              if (((m = s.memoizedState), (m = m !== null ? m.dehydrated : null), !m))
                throw Error(c(317));
              m[_t] = s;
            } else Fr(), (s.flags & 128) === 0 && (s.memoizedState = null), (s.flags |= 4);
            vl(s), (m = !1);
          } else
            (m = Dd()),
              t !== null && t.memoizedState !== null && (t.memoizedState.hydrationErrors = m),
              (m = !0);
          if (!m) return s.flags & 256 ? (Ta(s), s) : (Ta(s), null);
        }
        return (
          Ta(s),
          (s.flags & 128) !== 0
            ? ((s.lanes = a), s)
            : ((a = o !== null),
              (t = t !== null && t.memoizedState !== null),
              a &&
                ((o = s.child),
                (m = null),
                o.alternate !== null &&
                  o.alternate.memoizedState !== null &&
                  o.alternate.memoizedState.cachePool !== null &&
                  (m = o.alternate.memoizedState.cachePool.pool),
                (f = null),
                o.memoizedState !== null &&
                  o.memoizedState.cachePool !== null &&
                  (f = o.memoizedState.cachePool.pool),
                f !== m && (o.flags |= 2048)),
              a !== t && a && (s.child.flags |= 8192),
              ih(s, s.updateQueue),
              vl(s),
              null)
        );
      case 4:
        return (Ke(), t === null && Dj(s.stateNode.containerInfo), vl(s), null);
      case 10:
        return (_a(s.type), vl(s), null);
      case 19:
        if ((ne(ei), (o = s.memoizedState), o === null)) return (vl(s), null);
        if (((m = (s.flags & 128) !== 0), (f = o.rendering), f === null))
          if (m) Ud(o, !1);
          else {
            if (Ql !== 0 || (t !== null && (t.flags & 128) !== 0))
              for (t = s.child; t !== null; ) {
                if (((f = Qu(t)), f !== null)) {
                  for (
                    s.flags |= 128,
                      Ud(o, !1),
                      t = f.updateQueue,
                      s.updateQueue = t,
                      ih(s, t),
                      s.subtreeFlags = 0,
                      t = a,
                      a = s.child;
                    a !== null;
                  )
                    Po(a, t), (a = a.sibling);
                  return (ie(ei, (ei.current & 1) | 2), dn && Xa(s, o.treeForkCount), s.child);
                }
                t = t.sibling;
              }
            o.tail !== null &&
              ft() > dh &&
              ((s.flags |= 128), (m = !0), Ud(o, !1), (s.lanes = 4194304));
          }
        else {
          if (!m)
            if (((t = Qu(f)), t !== null)) {
              if (
                ((s.flags |= 128),
                (m = !0),
                (t = t.updateQueue),
                (s.updateQueue = t),
                ih(s, t),
                Ud(o, !0),
                o.tail === null && o.tailMode === "hidden" && !f.alternate && !dn)
              )
                return (vl(s), null);
            } else
              2 * ft() - o.renderingStartTime > dh &&
                a !== 536870912 &&
                ((s.flags |= 128), (m = !0), Ud(o, !1), (s.lanes = 4194304));
          o.isBackwards
            ? ((f.sibling = s.child), (s.child = f))
            : ((t = o.last), t !== null ? (t.sibling = f) : (s.child = f), (o.last = f));
        }
        return o.tail !== null
          ? ((t = o.tail),
            (o.rendering = t),
            (o.tail = t.sibling),
            (o.renderingStartTime = ft()),
            (t.sibling = null),
            (a = ei.current),
            ie(ei, m ? (a & 1) | 2 : a & 1),
            dn && Xa(s, o.treeForkCount),
            t)
          : (vl(s), null);
      case 22:
      case 23:
        return (
          Ta(s),
          Tx(),
          (o = s.memoizedState !== null),
          t !== null
            ? (t.memoizedState !== null) !== o && (s.flags |= 8192)
            : o && (s.flags |= 8192),
          o
            ? (a & 536870912) !== 0 &&
              (s.flags & 128) === 0 &&
              (vl(s), s.subtreeFlags & 6 && (s.flags |= 8192))
            : vl(s),
          (a = s.updateQueue),
          a !== null && ih(s, a.retryQueue),
          (a = null),
          t !== null &&
            t.memoizedState !== null &&
            t.memoizedState.cachePool !== null &&
            (a = t.memoizedState.cachePool.pool),
          (o = null),
          s.memoizedState !== null &&
            s.memoizedState.cachePool !== null &&
            (o = s.memoizedState.cachePool.pool),
          o !== a && (s.flags |= 2048),
          t !== null && ne(ro),
          null
        );
      case 24:
        return (
          (a = null),
          t !== null && (a = t.memoizedState.cache),
          s.memoizedState.cache !== a && (s.flags |= 2048),
          _a(zl),
          vl(s),
          null
        );
      case 25:
        return null;
      case 30:
        return null;
    }
    throw Error(c(156, s.tag));
  }
  function B1(t, s) {
    switch ((Md(s), s.tag)) {
      case 1:
        return ((t = s.flags), t & 65536 ? ((s.flags = (t & -65537) | 128), s) : null);
      case 3:
        return (
          _a(zl),
          Ke(),
          (t = s.flags),
          (t & 65536) !== 0 && (t & 128) === 0 ? ((s.flags = (t & -65537) | 128), s) : null
        );
      case 26:
      case 27:
      case 5:
        return (Ge(s), null);
      case 31:
        if (s.memoizedState !== null) {
          if ((Ta(s), s.alternate === null)) throw Error(c(340));
          Fr();
        }
        return ((t = s.flags), t & 65536 ? ((s.flags = (t & -65537) | 128), s) : null);
      case 13:
        if ((Ta(s), (t = s.memoizedState), t !== null && t.dehydrated !== null)) {
          if (s.alternate === null) throw Error(c(340));
          Fr();
        }
        return ((t = s.flags), t & 65536 ? ((s.flags = (t & -65537) | 128), s) : null);
      case 19:
        return (ne(ei), null);
      case 4:
        return (Ke(), null);
      case 10:
        return (_a(s.type), null);
      case 22:
      case 23:
        return (
          Ta(s),
          Tx(),
          t !== null && ne(ro),
          (t = s.flags),
          t & 65536 ? ((s.flags = (t & -65537) | 128), s) : null
        );
      case 24:
        return (_a(zl), null);
      case 25:
        return null;
      default:
        return null;
    }
  }
  function ag(t, s) {
    switch ((Md(s), s.tag)) {
      case 3:
        _a(zl), Ke();
        break;
      case 26:
      case 27:
      case 5:
        Ge(s);
        break;
      case 4:
        Ke();
        break;
      case 31:
        s.memoizedState !== null && Ta(s);
        break;
      case 13:
        Ta(s);
        break;
      case 19:
        ne(ei);
        break;
      case 10:
        _a(s.type);
        break;
      case 22:
      case 23:
        Ta(s), Tx(), t !== null && ne(ro);
        break;
      case 24:
        _a(zl);
    }
  }
  function Qd(t, s) {
    try {
      var a = s.updateQueue,
        o = a !== null ? a.lastEffect : null;
      if (o !== null) {
        var m = o.next;
        a = m;
        do {
          if ((a.tag & t) === t) {
            o = void 0;
            var f = a.create,
              R = a.inst;
            (o = f()), (R.destroy = o);
          }
          a = a.next;
        } while (a !== m);
      }
    } catch (V) {
      _n(s, s.return, V);
    }
  }
  function Cc(t, s, a) {
    try {
      var o = s.updateQueue,
        m = o !== null ? o.lastEffect : null;
      if (m !== null) {
        var f = m.next;
        o = f;
        do {
          if ((o.tag & t) === t) {
            var R = o.inst,
              V = R.destroy;
            if (V !== void 0) {
              (R.destroy = void 0), (m = s);
              var ue = a,
                we = V;
              try {
                we();
              } catch (Ve) {
                _n(m, ue, Ve);
              }
            }
          }
          o = o.next;
        } while (o !== f);
      }
    } catch (Ve) {
      _n(s, s.return, Ve);
    }
  }
  function rg(t) {
    var s = t.updateQueue;
    if (s !== null) {
      var a = t.stateNode;
      try {
        Xm(s, a);
      } catch (o) {
        _n(t, t.return, o);
      }
    }
  }
  function cg(t, s, a) {
    (a.props = xo(t.type, t.memoizedProps)), (a.state = t.memoizedState);
    try {
      a.componentWillUnmount();
    } catch (o) {
      _n(t, s, o);
    }
  }
  function Vd(t, s) {
    try {
      var a = t.ref;
      if (a !== null) {
        switch (t.tag) {
          case 26:
          case 27:
          case 5:
            var o = t.stateNode;
            break;
          case 30:
            o = t.stateNode;
            break;
          default:
            o = t.stateNode;
        }
        typeof a == "function" ? (t.refCleanup = a(o)) : (a.current = o);
      }
    } catch (m) {
      _n(t, s, m);
    }
  }
  function Cr(t, s) {
    var a = t.ref,
      o = t.refCleanup;
    if (a !== null)
      if (typeof o == "function")
        try {
          o();
        } catch (m) {
          _n(t, s, m);
        } finally {
          (t.refCleanup = null), (t = t.alternate), t != null && (t.refCleanup = null);
        }
      else if (typeof a == "function")
        try {
          a(null);
        } catch (m) {
          _n(t, s, m);
        }
      else a.current = null;
  }
  function og(t) {
    var s = t.type,
      a = t.memoizedProps,
      o = t.stateNode;
    try {
      e: switch (s) {
        case "button":
        case "input":
        case "select":
        case "textarea":
          a.autoFocus && o.focus();
          break e;
        case "img":
          a.src ? (o.src = a.src) : a.srcSet && (o.srcset = a.srcSet);
      }
    } catch (m) {
      _n(t, t.return, m);
    }
  }
  function oj(t, s, a) {
    try {
      var o = t.stateNode;
      iS(o, t.type, a, s), (o[es] = s);
    } catch (m) {
      _n(t, t.return, m);
    }
  }
  function dg(t) {
    return (
      t.tag === 5 || t.tag === 3 || t.tag === 26 || (t.tag === 27 && Dc(t.type)) || t.tag === 4
    );
  }
  function dj(t) {
    e: for (;;) {
      for (; t.sibling === null; ) {
        if (t.return === null || dg(t.return)) return null;
        t = t.return;
      }
      for (
        t.sibling.return = t.return, t = t.sibling;
        t.tag !== 5 && t.tag !== 6 && t.tag !== 18;
      ) {
        if ((t.tag === 27 && Dc(t.type)) || t.flags & 2 || t.child === null || t.tag === 4)
          continue e;
        (t.child.return = t), (t = t.child);
      }
      if (!(t.flags & 2)) return t.stateNode;
    }
  }
  function uj(t, s, a) {
    var o = t.tag;
    if (o === 5 || o === 6)
      (t = t.stateNode),
        s
          ? (a.nodeType === 9
              ? a.body
              : a.nodeName === "HTML"
                ? a.ownerDocument.body
                : a
            ).insertBefore(t, s)
          : ((s = a.nodeType === 9 ? a.body : a.nodeName === "HTML" ? a.ownerDocument.body : a),
            s.appendChild(t),
            (a = a._reactRootContainer),
            a != null || s.onclick !== null || (s.onclick = Us));
    else if (
      o !== 4 &&
      (o === 27 && Dc(t.type) && ((a = t.stateNode), (s = null)), (t = t.child), t !== null)
    )
      for (uj(t, s, a), t = t.sibling; t !== null; ) uj(t, s, a), (t = t.sibling);
  }
  function ah(t, s, a) {
    var o = t.tag;
    if (o === 5 || o === 6) (t = t.stateNode), s ? a.insertBefore(t, s) : a.appendChild(t);
    else if (o !== 4 && (o === 27 && Dc(t.type) && (a = t.stateNode), (t = t.child), t !== null))
      for (ah(t, s, a), t = t.sibling; t !== null; ) ah(t, s, a), (t = t.sibling);
  }
  function ug(t) {
    var s = t.stateNode,
      a = t.memoizedProps;
    try {
      for (var o = t.type, m = s.attributes; m.length; ) s.removeAttributeNode(m[0]);
      Zi(s, o, a), (s[_t] = t), (s[es] = a);
    } catch (f) {
      _n(t, t.return, f);
    }
  }
  var Xr = !1,
    di = !1,
    hj = !1,
    hg = typeof WeakSet == "function" ? WeakSet : Set,
    Ni = null;
  function O1(t, s) {
    if (((t = t.containerInfo), (Rj = wh), (t = uc(t)), Xc(t))) {
      if ("selectionStart" in t) var a = { start: t.selectionStart, end: t.selectionEnd };
      else
        e: {
          a = ((a = t.ownerDocument) && a.defaultView) || window;
          var o = a.getSelection && a.getSelection();
          if (o && o.rangeCount !== 0) {
            a = o.anchorNode;
            var m = o.anchorOffset,
              f = o.focusNode;
            o = o.focusOffset;
            try {
              a.nodeType, f.nodeType;
            } catch {
              a = null;
              break e;
            }
            var R = 0,
              V = -1,
              ue = -1,
              we = 0,
              Ve = 0,
              $e = t,
              Te = null;
            t: for (;;) {
              for (
                var Oe;
                $e !== a || (m !== 0 && $e.nodeType !== 3) || (V = R + m),
                  $e !== f || (o !== 0 && $e.nodeType !== 3) || (ue = R + o),
                  $e.nodeType === 3 && (R += $e.nodeValue.length),
                  (Oe = $e.firstChild) !== null;
              )
                (Te = $e), ($e = Oe);
              for (;;) {
                if ($e === t) break t;
                if (
                  (Te === a && ++we === m && (V = R),
                  Te === f && ++Ve === o && (ue = R),
                  (Oe = $e.nextSibling) !== null)
                )
                  break;
                ($e = Te), (Te = $e.parentNode);
              }
              $e = Oe;
            }
            a = V === -1 || ue === -1 ? null : { start: V, end: ue };
          } else a = null;
        }
      a = a || { start: 0, end: 0 };
    } else a = null;
    for (Zj = { focusedElem: t, selectionRange: a }, wh = !1, Ni = s; Ni !== null; )
      if (((s = Ni), (t = s.child), (s.subtreeFlags & 1028) !== 0 && t !== null))
        (t.return = s), (Ni = t);
      else
        for (; Ni !== null; ) {
          switch (((s = Ni), (f = s.alternate), (t = s.flags), s.tag)) {
            case 0:
              if (
                (t & 4) !== 0 &&
                ((t = s.updateQueue), (t = t !== null ? t.events : null), t !== null)
              )
                for (a = 0; a < t.length; a++) (m = t[a]), (m.ref.impl = m.nextImpl);
              break;
            case 11:
            case 15:
              break;
            case 1:
              if ((t & 1024) !== 0 && f !== null) {
                (t = void 0),
                  (a = s),
                  (m = f.memoizedProps),
                  (f = f.memoizedState),
                  (o = a.stateNode);
                try {
                  var Zt = xo(a.type, m);
                  (t = o.getSnapshotBeforeUpdate(Zt, f)),
                    (o.__reactInternalSnapshotBeforeUpdate = t);
                } catch (ss) {
                  _n(a, a.return, ss);
                }
              }
              break;
            case 3:
              if ((t & 1024) !== 0) {
                if (((t = s.stateNode.containerInfo), (a = t.nodeType), a === 9)) Bj(t);
                else if (a === 1)
                  switch (t.nodeName) {
                    case "HEAD":
                    case "HTML":
                    case "BODY":
                      Bj(t);
                      break;
                    default:
                      t.textContent = "";
                  }
              }
              break;
            case 5:
            case 26:
            case 27:
            case 6:
            case 4:
            case 17:
              break;
            default:
              if ((t & 1024) !== 0) throw Error(c(163));
          }
          if (((t = s.sibling), t !== null)) {
            (t.return = s.return), (Ni = t);
            break;
          }
          Ni = s.return;
        }
  }
  function xg(t, s, a) {
    var o = a.flags;
    switch (a.tag) {
      case 0:
      case 11:
      case 15:
        _r(t, a), o & 4 && Qd(5, a);
        break;
      case 1:
        if ((_r(t, a), o & 4))
          if (((t = a.stateNode), s === null))
            try {
              t.componentDidMount();
            } catch (R) {
              _n(a, a.return, R);
            }
          else {
            var m = xo(a.type, s.memoizedProps);
            s = s.memoizedState;
            try {
              t.componentDidUpdate(m, s, t.__reactInternalSnapshotBeforeUpdate);
            } catch (R) {
              _n(a, a.return, R);
            }
          }
        o & 64 && rg(a), o & 512 && Vd(a, a.return);
        break;
      case 3:
        if ((_r(t, a), o & 64 && ((t = a.updateQueue), t !== null))) {
          if (((s = null), a.child !== null))
            switch (a.child.tag) {
              case 27:
              case 5:
                s = a.child.stateNode;
                break;
              case 1:
                s = a.child.stateNode;
            }
          try {
            Xm(t, s);
          } catch (R) {
            _n(a, a.return, R);
          }
        }
        break;
      case 27:
        s === null && o & 4 && ug(a);
      case 26:
      case 5:
        _r(t, a), s === null && o & 4 && og(a), o & 512 && Vd(a, a.return);
        break;
      case 12:
        _r(t, a);
        break;
      case 31:
        _r(t, a), o & 4 && mg(t, a);
        break;
      case 13:
        _r(t, a),
          o & 4 && bg(t, a),
          o & 64 &&
            ((t = a.memoizedState),
            t !== null && ((t = t.dehydrated), t !== null && ((a = V1.bind(null, a)), xS(t, a))));
        break;
      case 22:
        if (((o = a.memoizedState !== null || Xr), !o)) {
          (s = (s !== null && s.memoizedState !== null) || di), (m = Xr);
          var f = di;
          (Xr = o),
            (di = s) && !f ? ec(t, a, (a.subtreeFlags & 8772) !== 0) : _r(t, a),
            (Xr = m),
            (di = f);
        }
        break;
      case 30:
        break;
      default:
        _r(t, a);
    }
  }
  function jg(t) {
    var s = t.alternate;
    s !== null && ((t.alternate = null), jg(s)),
      (t.child = null),
      (t.deletions = null),
      (t.sibling = null),
      t.tag === 5 && ((s = t.stateNode), s !== null && jn(s)),
      (t.stateNode = null),
      (t.return = null),
      (t.dependencies = null),
      (t.memoizedProps = null),
      (t.memoizedState = null),
      (t.pendingProps = null),
      (t.stateNode = null),
      (t.updateQueue = null);
  }
  var Rl = null,
    xa = !1;
  function $r(t, s, a) {
    for (a = a.child; a !== null; ) pg(t, s, a), (a = a.sibling);
  }
  function pg(t, s, a) {
    if (at && typeof at.onCommitFiberUnmount == "function")
      try {
        at.onCommitFiberUnmount(et, a);
      } catch {}
    switch (a.tag) {
      case 26:
        di || Cr(a, s),
          $r(t, s, a),
          a.memoizedState
            ? a.memoizedState.count--
            : a.stateNode && ((a = a.stateNode), a.parentNode.removeChild(a));
        break;
      case 27:
        di || Cr(a, s);
        var o = Rl,
          m = xa;
        Dc(a.type) && ((Rl = a.stateNode), (xa = !1)),
          $r(t, s, a),
          su(a.stateNode),
          (Rl = o),
          (xa = m);
        break;
      case 5:
        di || Cr(a, s);
      case 6:
        if (((o = Rl), (m = xa), (Rl = null), $r(t, s, a), (Rl = o), (xa = m), Rl !== null))
          if (xa)
            try {
              (Rl.nodeType === 9
                ? Rl.body
                : Rl.nodeName === "HTML"
                  ? Rl.ownerDocument.body
                  : Rl
              ).removeChild(a.stateNode);
            } catch (f) {
              _n(a, s, f);
            }
          else
            try {
              Rl.removeChild(a.stateNode);
            } catch (f) {
              _n(a, s, f);
            }
        break;
      case 18:
        Rl !== null &&
          (xa
            ? ((t = Rl),
              cf(
                t.nodeType === 9 ? t.body : t.nodeName === "HTML" ? t.ownerDocument.body : t,
                a.stateNode,
              ),
              nd(t))
            : cf(Rl, a.stateNode));
        break;
      case 4:
        (o = Rl),
          (m = xa),
          (Rl = a.stateNode.containerInfo),
          (xa = !0),
          $r(t, s, a),
          (Rl = o),
          (xa = m);
        break;
      case 0:
      case 11:
      case 14:
      case 15:
        Cc(2, a, s), di || Cc(4, a, s), $r(t, s, a);
        break;
      case 1:
        di ||
          (Cr(a, s), (o = a.stateNode), typeof o.componentWillUnmount == "function" && cg(a, s, o)),
          $r(t, s, a);
        break;
      case 21:
        $r(t, s, a);
        break;
      case 22:
        (di = (o = di) || a.memoizedState !== null), $r(t, s, a), (di = o);
        break;
      default:
        $r(t, s, a);
    }
  }
  function mg(t, s) {
    if (
      s.memoizedState === null &&
      ((t = s.alternate), t !== null && ((t = t.memoizedState), t !== null))
    ) {
      t = t.dehydrated;
      try {
        nd(t);
      } catch (a) {
        _n(s, s.return, a);
      }
    }
  }
  function bg(t, s) {
    if (
      s.memoizedState === null &&
      ((t = s.alternate),
      t !== null && ((t = t.memoizedState), t !== null && ((t = t.dehydrated), t !== null)))
    )
      try {
        nd(t);
      } catch (a) {
        _n(s, s.return, a);
      }
  }
  function L1(t) {
    switch (t.tag) {
      case 31:
      case 13:
      case 19:
        var s = t.stateNode;
        return (s === null && (s = t.stateNode = new hg()), s);
      case 22:
        return (
          (t = t.stateNode), (s = t._retryCache), s === null && (s = t._retryCache = new hg()), s
        );
      default:
        throw Error(c(435, t.tag));
    }
  }
  function rh(t, s) {
    var a = L1(t);
    s.forEach(function (o) {
      if (!a.has(o)) {
        a.add(o);
        var m = K1.bind(null, t, o);
        o.then(m, m);
      }
    });
  }
  function ja(t, s) {
    var a = s.deletions;
    if (a !== null)
      for (var o = 0; o < a.length; o++) {
        var m = a[o],
          f = t,
          R = s,
          V = R;
        e: for (; V !== null; ) {
          switch (V.tag) {
            case 27:
              if (Dc(V.type)) {
                (Rl = V.stateNode), (xa = !1);
                break e;
              }
              break;
            case 5:
              (Rl = V.stateNode), (xa = !1);
              break e;
            case 3:
            case 4:
              (Rl = V.stateNode.containerInfo), (xa = !0);
              break e;
          }
          V = V.return;
        }
        if (Rl === null) throw Error(c(160));
        pg(f, R, m),
          (Rl = null),
          (xa = !1),
          (f = m.alternate),
          f !== null && (f.return = null),
          (m.return = null);
      }
    if (s.subtreeFlags & 13886) for (s = s.child; s !== null; ) gg(s, t), (s = s.sibling);
  }
  var er = null;
  function gg(t, s) {
    var a = t.alternate,
      o = t.flags;
    switch (t.tag) {
      case 0:
      case 11:
      case 14:
      case 15:
        ja(s, t), pa(t), o & 4 && (Cc(3, t, t.return), Qd(3, t), Cc(5, t, t.return));
        break;
      case 1:
        ja(s, t),
          pa(t),
          o & 512 && (di || a === null || Cr(a, a.return)),
          o & 64 &&
            Xr &&
            ((t = t.updateQueue),
            t !== null &&
              ((o = t.callbacks),
              o !== null &&
                ((a = t.shared.hiddenCallbacks),
                (t.shared.hiddenCallbacks = a === null ? o : a.concat(o)))));
        break;
      case 26:
        var m = er;
        if ((ja(s, t), pa(t), o & 512 && (di || a === null || Cr(a, a.return)), o & 4)) {
          var f = a !== null ? a.memoizedState : null;
          if (((o = t.memoizedState), a === null))
            if (o === null)
              if (t.stateNode === null) {
                e: {
                  (o = t.type), (a = t.memoizedProps), (m = m.ownerDocument || m);
                  t: switch (o) {
                    case "title":
                      (f = m.getElementsByTagName("title")[0]),
                        (!f ||
                          f[Ls] ||
                          f[_t] ||
                          f.namespaceURI === "http://www.w3.org/2000/svg" ||
                          f.hasAttribute("itemprop")) &&
                          ((f = m.createElement(o)),
                          m.head.insertBefore(f, m.querySelector("head > title"))),
                        Zi(f, o, a),
                        (f[_t] = t),
                        Ot(f),
                        (o = f);
                      break e;
                    case "link":
                      var R = ff("link", "href", m).get(o + (a.href || ""));
                      if (R) {
                        for (var V = 0; V < R.length; V++)
                          if (
                            ((f = R[V]),
                            f.getAttribute("href") ===
                              (a.href == null || a.href === "" ? null : a.href) &&
                              f.getAttribute("rel") === (a.rel == null ? null : a.rel) &&
                              f.getAttribute("title") === (a.title == null ? null : a.title) &&
                              f.getAttribute("crossorigin") ===
                                (a.crossOrigin == null ? null : a.crossOrigin))
                          ) {
                            R.splice(V, 1);
                            break t;
                          }
                      }
                      (f = m.createElement(o)), Zi(f, o, a), m.head.appendChild(f);
                      break;
                    case "meta":
                      if ((R = ff("meta", "content", m).get(o + (a.content || "")))) {
                        for (V = 0; V < R.length; V++)
                          if (
                            ((f = R[V]),
                            f.getAttribute("content") ===
                              (a.content == null ? null : "" + a.content) &&
                              f.getAttribute("name") === (a.name == null ? null : a.name) &&
                              f.getAttribute("property") ===
                                (a.property == null ? null : a.property) &&
                              f.getAttribute("http-equiv") ===
                                (a.httpEquiv == null ? null : a.httpEquiv) &&
                              f.getAttribute("charset") === (a.charSet == null ? null : a.charSet))
                          ) {
                            R.splice(V, 1);
                            break t;
                          }
                      }
                      (f = m.createElement(o)), Zi(f, o, a), m.head.appendChild(f);
                      break;
                    default:
                      throw Error(c(468, o));
                  }
                  (f[_t] = t), Ot(f), (o = f);
                }
                t.stateNode = o;
              } else yf(m, t.type, t.stateNode);
            else t.stateNode = gf(m, o, t.memoizedProps);
          else
            f !== o
              ? (f === null
                  ? a.stateNode !== null && ((a = a.stateNode), a.parentNode.removeChild(a))
                  : f.count--,
                o === null ? yf(m, t.type, t.stateNode) : gf(m, o, t.memoizedProps))
              : o === null && t.stateNode !== null && oj(t, t.memoizedProps, a.memoizedProps);
        }
        break;
      case 27:
        ja(s, t),
          pa(t),
          o & 512 && (di || a === null || Cr(a, a.return)),
          a !== null && o & 4 && oj(t, t.memoizedProps, a.memoizedProps);
        break;
      case 5:
        if ((ja(s, t), pa(t), o & 512 && (di || a === null || Cr(a, a.return)), t.flags & 32)) {
          m = t.stateNode;
          try {
            Fs(m, "");
          } catch (Zt) {
            _n(t, t.return, Zt);
          }
        }
        o & 4 &&
          t.stateNode != null &&
          ((m = t.memoizedProps), oj(t, m, a !== null ? a.memoizedProps : m)),
          o & 1024 && (hj = !0);
        break;
      case 6:
        if ((ja(s, t), pa(t), o & 4)) {
          if (t.stateNode === null) throw Error(c(162));
          (o = t.memoizedProps), (a = t.stateNode);
          try {
            a.nodeValue = o;
          } catch (Zt) {
            _n(t, t.return, Zt);
          }
        }
        break;
      case 3:
        if (
          ((Ch = null),
          (m = er),
          (er = vh(s.containerInfo)),
          ja(s, t),
          (er = m),
          pa(t),
          o & 4 && a !== null && a.memoizedState.isDehydrated)
        )
          try {
            nd(s.containerInfo);
          } catch (Zt) {
            _n(t, t.return, Zt);
          }
        hj && ((hj = !1), fg(t));
        break;
      case 4:
        (o = er), (er = vh(t.stateNode.containerInfo)), ja(s, t), pa(t), (er = o);
        break;
      case 12:
        ja(s, t), pa(t);
        break;
      case 31:
        ja(s, t),
          pa(t),
          o & 4 && ((o = t.updateQueue), o !== null && ((t.updateQueue = null), rh(t, o)));
        break;
      case 13:
        ja(s, t),
          pa(t),
          t.child.flags & 8192 &&
            (t.memoizedState !== null) != (a !== null && a.memoizedState !== null) &&
            (oh = ft()),
          o & 4 && ((o = t.updateQueue), o !== null && ((t.updateQueue = null), rh(t, o)));
        break;
      case 22:
        m = t.memoizedState !== null;
        var ue = a !== null && a.memoizedState !== null,
          we = Xr,
          Ve = di;
        if (((Xr = we || m), (di = Ve || ue), ja(s, t), (di = Ve), (Xr = we), pa(t), o & 8192))
          e: for (
            s = t.stateNode,
              s._visibility = m ? s._visibility & -2 : s._visibility | 1,
              m && (a === null || ue || Xr || di || jo(t)),
              a = null,
              s = t;
            ;
          ) {
            if (s.tag === 5 || s.tag === 26) {
              if (a === null) {
                ue = a = s;
                try {
                  if (((f = ue.stateNode), m))
                    (R = f.style),
                      typeof R.setProperty == "function"
                        ? R.setProperty("display", "none", "important")
                        : (R.display = "none");
                  else {
                    V = ue.stateNode;
                    var $e = ue.memoizedProps.style,
                      Te = $e != null && $e.hasOwnProperty("display") ? $e.display : null;
                    V.style.display = Te == null || typeof Te == "boolean" ? "" : ("" + Te).trim();
                  }
                } catch (Zt) {
                  _n(ue, ue.return, Zt);
                }
              }
            } else if (s.tag === 6) {
              if (a === null) {
                ue = s;
                try {
                  ue.stateNode.nodeValue = m ? "" : ue.memoizedProps;
                } catch (Zt) {
                  _n(ue, ue.return, Zt);
                }
              }
            } else if (s.tag === 18) {
              if (a === null) {
                ue = s;
                try {
                  var Oe = ue.stateNode;
                  m ? of(Oe, !0) : of(ue.stateNode, !1);
                } catch (Zt) {
                  _n(ue, ue.return, Zt);
                }
              }
            } else if (
              ((s.tag !== 22 && s.tag !== 23) || s.memoizedState === null || s === t) &&
              s.child !== null
            ) {
              (s.child.return = s), (s = s.child);
              continue;
            }
            if (s === t) break e;
            for (; s.sibling === null; ) {
              if (s.return === null || s.return === t) break e;
              a === s && (a = null), (s = s.return);
            }
            a === s && (a = null), (s.sibling.return = s.return), (s = s.sibling);
          }
        o & 4 &&
          ((o = t.updateQueue),
          o !== null && ((a = o.retryQueue), a !== null && ((o.retryQueue = null), rh(t, a))));
        break;
      case 19:
        ja(s, t),
          pa(t),
          o & 4 && ((o = t.updateQueue), o !== null && ((t.updateQueue = null), rh(t, o)));
        break;
      case 30:
        break;
      case 21:
        break;
      default:
        ja(s, t), pa(t);
    }
  }
  function pa(t) {
    var s = t.flags;
    if (s & 2) {
      try {
        for (var a, o = t.return; o !== null; ) {
          if (dg(o)) {
            a = o;
            break;
          }
          o = o.return;
        }
        if (a == null) throw Error(c(160));
        switch (a.tag) {
          case 27:
            var m = a.stateNode,
              f = dj(t);
            ah(t, f, m);
            break;
          case 5:
            var R = a.stateNode;
            a.flags & 32 && (Fs(R, ""), (a.flags &= -33));
            var V = dj(t);
            ah(t, V, R);
            break;
          case 3:
          case 4:
            var ue = a.stateNode.containerInfo,
              we = dj(t);
            uj(t, we, ue);
            break;
          default:
            throw Error(c(161));
        }
      } catch (Ve) {
        _n(t, t.return, Ve);
      }
      t.flags &= -3;
    }
    s & 4096 && (t.flags &= -4097);
  }
  function fg(t) {
    if (t.subtreeFlags & 1024)
      for (t = t.child; t !== null; ) {
        var s = t;
        fg(s), s.tag === 5 && s.flags & 1024 && s.stateNode.reset(), (t = t.sibling);
      }
  }
  function _r(t, s) {
    if (s.subtreeFlags & 8772)
      for (s = s.child; s !== null; ) xg(t, s.alternate, s), (s = s.sibling);
  }
  function jo(t) {
    for (t = t.child; t !== null; ) {
      var s = t;
      switch (s.tag) {
        case 0:
        case 11:
        case 14:
        case 15:
          Cc(4, s, s.return), jo(s);
          break;
        case 1:
          Cr(s, s.return);
          var a = s.stateNode;
          typeof a.componentWillUnmount == "function" && cg(s, s.return, a), jo(s);
          break;
        case 27:
          su(s.stateNode);
        case 26:
        case 5:
          Cr(s, s.return), jo(s);
          break;
        case 22:
          s.memoizedState === null && jo(s);
          break;
        case 30:
          jo(s);
          break;
        default:
          jo(s);
      }
      t = t.sibling;
    }
  }
  function ec(t, s, a) {
    for (a = a && (s.subtreeFlags & 8772) !== 0, s = s.child; s !== null; ) {
      var o = s.alternate,
        m = t,
        f = s,
        R = f.flags;
      switch (f.tag) {
        case 0:
        case 11:
        case 15:
          ec(m, f, a), Qd(4, f);
          break;
        case 1:
          if ((ec(m, f, a), (o = f), (m = o.stateNode), typeof m.componentDidMount == "function"))
            try {
              m.componentDidMount();
            } catch (we) {
              _n(o, o.return, we);
            }
          if (((o = f), (m = o.updateQueue), m !== null)) {
            var V = o.stateNode;
            try {
              var ue = m.shared.hiddenCallbacks;
              if (ue !== null)
                for (m.shared.hiddenCallbacks = null, m = 0; m < ue.length; m++) qm(ue[m], V);
            } catch (we) {
              _n(o, o.return, we);
            }
          }
          a && R & 64 && rg(f), Vd(f, f.return);
          break;
        case 27:
          ug(f);
        case 26:
        case 5:
          ec(m, f, a), a && o === null && R & 4 && og(f), Vd(f, f.return);
          break;
        case 12:
          ec(m, f, a);
          break;
        case 31:
          ec(m, f, a), a && R & 4 && mg(m, f);
          break;
        case 13:
          ec(m, f, a), a && R & 4 && bg(m, f);
          break;
        case 22:
          f.memoizedState === null && ec(m, f, a), Vd(f, f.return);
          break;
        case 30:
          break;
        default:
          ec(m, f, a);
      }
      s = s.sibling;
    }
  }
  function xj(t, s) {
    var a = null;
    t !== null &&
      t.memoizedState !== null &&
      t.memoizedState.cachePool !== null &&
      (a = t.memoizedState.cachePool.pool),
      (t = null),
      s.memoizedState !== null &&
        s.memoizedState.cachePool !== null &&
        (t = s.memoizedState.cachePool.pool),
      t !== a && (t != null && t.refCount++, a != null && Rd(a));
  }
  function jj(t, s) {
    (t = null),
      s.alternate !== null && (t = s.alternate.memoizedState.cache),
      (s = s.memoizedState.cache),
      s !== t && (s.refCount++, t != null && Rd(t));
  }
  function tr(t, s, a, o) {
    if (s.subtreeFlags & 10256) for (s = s.child; s !== null; ) yg(t, s, a, o), (s = s.sibling);
  }
  function yg(t, s, a, o) {
    var m = s.flags;
    switch (s.tag) {
      case 0:
      case 11:
      case 15:
        tr(t, s, a, o), m & 2048 && Qd(9, s);
        break;
      case 1:
        tr(t, s, a, o);
        break;
      case 3:
        tr(t, s, a, o),
          m & 2048 &&
            ((t = null),
            s.alternate !== null && (t = s.alternate.memoizedState.cache),
            (s = s.memoizedState.cache),
            s !== t && (s.refCount++, t != null && Rd(t)));
        break;
      case 12:
        if (m & 2048) {
          tr(t, s, a, o), (t = s.stateNode);
          try {
            var f = s.memoizedProps,
              R = f.id,
              V = f.onPostCommit;
            typeof V == "function" &&
              V(R, s.alternate === null ? "mount" : "update", t.passiveEffectDuration, -0);
          } catch (ue) {
            _n(s, s.return, ue);
          }
        } else tr(t, s, a, o);
        break;
      case 31:
        tr(t, s, a, o);
        break;
      case 13:
        tr(t, s, a, o);
        break;
      case 23:
        break;
      case 22:
        (f = s.stateNode),
          (R = s.alternate),
          s.memoizedState !== null
            ? f._visibility & 2
              ? tr(t, s, a, o)
              : Kd(t, s)
            : f._visibility & 2
              ? tr(t, s, a, o)
              : ((f._visibility |= 2), Qo(t, s, a, o, (s.subtreeFlags & 10256) !== 0 || !1)),
          m & 2048 && xj(R, s);
        break;
      case 24:
        tr(t, s, a, o), m & 2048 && jj(s.alternate, s);
        break;
      default:
        tr(t, s, a, o);
    }
  }
  function Qo(t, s, a, o, m) {
    for (m = m && ((s.subtreeFlags & 10256) !== 0 || !1), s = s.child; s !== null; ) {
      var f = t,
        R = s,
        V = a,
        ue = o,
        we = R.flags;
      switch (R.tag) {
        case 0:
        case 11:
        case 15:
          Qo(f, R, V, ue, m), Qd(8, R);
          break;
        case 23:
          break;
        case 22:
          var Ve = R.stateNode;
          R.memoizedState !== null
            ? Ve._visibility & 2
              ? Qo(f, R, V, ue, m)
              : Kd(f, R)
            : ((Ve._visibility |= 2), Qo(f, R, V, ue, m)),
            m && we & 2048 && xj(R.alternate, R);
          break;
        case 24:
          Qo(f, R, V, ue, m), m && we & 2048 && jj(R.alternate, R);
          break;
        default:
          Qo(f, R, V, ue, m);
      }
      s = s.sibling;
    }
  }
  function Kd(t, s) {
    if (s.subtreeFlags & 10256)
      for (s = s.child; s !== null; ) {
        var a = t,
          o = s,
          m = o.flags;
        switch (o.tag) {
          case 22:
            Kd(a, o), m & 2048 && xj(o.alternate, o);
            break;
          case 24:
            Kd(a, o), m & 2048 && jj(o.alternate, o);
            break;
          default:
            Kd(a, o);
        }
        s = s.sibling;
      }
  }
  var Jd = 8192;
  function Vo(t, s, a) {
    if (t.subtreeFlags & Jd) for (t = t.child; t !== null; ) vg(t, s, a), (t = t.sibling);
  }
  function vg(t, s, a) {
    switch (t.tag) {
      case 26:
        Vo(t, s, a),
          t.flags & Jd && t.memoizedState !== null && kS(a, er, t.memoizedState, t.memoizedProps);
        break;
      case 5:
        Vo(t, s, a);
        break;
      case 3:
      case 4:
        var o = er;
        (er = vh(t.stateNode.containerInfo)), Vo(t, s, a), (er = o);
        break;
      case 22:
        t.memoizedState === null &&
          ((o = t.alternate),
          o !== null && o.memoizedState !== null
            ? ((o = Jd), (Jd = 16777216), Vo(t, s, a), (Jd = o))
            : Vo(t, s, a));
        break;
      default:
        Vo(t, s, a);
    }
  }
  function Ig(t) {
    var s = t.alternate;
    if (s !== null && ((t = s.child), t !== null)) {
      s.child = null;
      do (s = t.sibling), (t.sibling = null), (t = s);
      while (t !== null);
    }
  }
  function qd(t) {
    var s = t.deletions;
    if ((t.flags & 16) !== 0) {
      if (s !== null)
        for (var a = 0; a < s.length; a++) {
          var o = s[a];
          (Ni = o), Sg(o, t);
        }
      Ig(t);
    }
    if (t.subtreeFlags & 10256) for (t = t.child; t !== null; ) Cg(t), (t = t.sibling);
  }
  function Cg(t) {
    switch (t.tag) {
      case 0:
      case 11:
      case 15:
        qd(t), t.flags & 2048 && Cc(9, t, t.return);
        break;
      case 3:
        qd(t);
        break;
      case 12:
        qd(t);
        break;
      case 22:
        var s = t.stateNode;
        t.memoizedState !== null && s._visibility & 2 && (t.return === null || t.return.tag !== 13)
          ? ((s._visibility &= -3), ch(t))
          : qd(t);
        break;
      default:
        qd(t);
    }
  }
  function ch(t) {
    var s = t.deletions;
    if ((t.flags & 16) !== 0) {
      if (s !== null)
        for (var a = 0; a < s.length; a++) {
          var o = s[a];
          (Ni = o), Sg(o, t);
        }
      Ig(t);
    }
    for (t = t.child; t !== null; ) {
      switch (((s = t), s.tag)) {
        case 0:
        case 11:
        case 15:
          Cc(8, s, s.return), ch(s);
          break;
        case 22:
          (a = s.stateNode), a._visibility & 2 && ((a._visibility &= -3), ch(s));
          break;
        default:
          ch(s);
      }
      t = t.sibling;
    }
  }
  function Sg(t, s) {
    for (; Ni !== null; ) {
      var a = Ni;
      switch (a.tag) {
        case 0:
        case 11:
        case 15:
          Cc(8, a, s);
          break;
        case 23:
        case 22:
          if (a.memoizedState !== null && a.memoizedState.cachePool !== null) {
            var o = a.memoizedState.cachePool.pool;
            o != null && o.refCount++;
          }
          break;
        case 24:
          Rd(a.memoizedState.cache);
      }
      if (((o = a.child), o !== null)) (o.return = a), (Ni = o);
      else
        e: for (a = t; Ni !== null; ) {
          o = Ni;
          var m = o.sibling,
            f = o.return;
          if ((jg(o), o === a)) {
            Ni = null;
            break e;
          }
          if (m !== null) {
            (m.return = f), (Ni = m);
            break e;
          }
          Ni = f;
        }
    }
  }
  var H1 = {
      getCacheForType: function (t) {
        var s = P(zl),
          a = s.data.get(t);
        return (a === void 0 && ((a = t()), s.data.set(t, a)), a);
      },
      cacheSignal: function () {
        return P(zl).controller.signal;
      },
    },
    G1 = typeof WeakMap == "function" ? WeakMap : Map,
    Wn = 0,
    hl = null,
    un = null,
    mn = 0,
    $n = 0,
    za = null,
    Sc = !1,
    Ko = !1,
    pj = !1,
    tc = 0,
    Ql = 0,
    kc = 0,
    po = 0,
    mj = 0,
    Ra = 0,
    Jo = 0,
    Xd = null,
    ma = null,
    bj = !1,
    oh = 0,
    kg = 0,
    dh = 1 / 0,
    uh = null,
    Nc = null,
    Ii = 0,
    wc = null,
    qo = null,
    sc = 0,
    gj = 0,
    fj = null,
    Ng = null,
    $d = 0,
    yj = null;
  function Za() {
    return (Wn & 2) !== 0 && mn !== 0 ? mn & -mn : B.T !== null ? Nj() : yn();
  }
  function wg() {
    if (Ra === 0)
      if ((mn & 536870912) === 0 || dn) {
        var t = Ce;
        (Ce <<= 1), (Ce & 3932160) === 0 && (Ce = 262144), (Ra = t);
      } else Ra = 536870912;
    return ((t = Da.current), t !== null && (t.flags |= 32), Ra);
  }
  function ba(t, s, a) {
    ((t === hl && ($n === 2 || $n === 9)) || t.cancelPendingCommit !== null) &&
      (Xo(t, 0), Mc(t, mn, Ra, !1)),
      Jt(t, a),
      ((Wn & 2) === 0 || t !== hl) &&
        (t === hl && ((Wn & 2) === 0 && (po |= a), Ql === 4 && Mc(t, mn, Ra, !1)), Sr(t));
  }
  function Mg(t, s, a) {
    if ((Wn & 6) !== 0) throw Error(c(327));
    var o = (!a && (s & 127) === 0 && (s & t.expiredLanes) === 0) || ye(t, s),
      m = o ? F1(t, s) : Ij(t, s, !0),
      f = o;
    do {
      if (m === 0) {
        Ko && !o && Mc(t, s, 0, !1);
        break;
      } else {
        if (((a = t.current.alternate), f && !Y1(a))) {
          (m = Ij(t, s, !1)), (f = !1);
          continue;
        }
        if (m === 2) {
          if (((f = s), t.errorRecoveryDisabledLanes & f)) var R = 0;
          else (R = t.pendingLanes & -536870913), (R = R !== 0 ? R : R & 536870912 ? 536870912 : 0);
          if (R !== 0) {
            s = R;
            e: {
              var V = t;
              m = Xd;
              var ue = V.current.memoizedState.isDehydrated;
              if ((ue && (Xo(V, R).flags |= 256), (R = Ij(V, R, !1)), R !== 2)) {
                if (pj && !ue) {
                  (V.errorRecoveryDisabledLanes |= f), (po |= f), (m = 4);
                  break e;
                }
                (f = ma), (ma = m), f !== null && (ma === null ? (ma = f) : ma.push.apply(ma, f));
              }
              m = R;
            }
            if (((f = !1), m !== 2)) continue;
          }
        }
        if (m === 1) {
          Xo(t, 0), Mc(t, s, 0, !0);
          break;
        }
        e: {
          switch (((o = t), (f = m), f)) {
            case 0:
            case 1:
              throw Error(c(345));
            case 4:
              if ((s & 4194048) !== s) break;
            case 6:
              Mc(o, s, Ra, !Sc);
              break e;
            case 2:
              ma = null;
              break;
            case 3:
            case 5:
              break;
            default:
              throw Error(c(329));
          }
          if ((s & 62914560) === s && ((m = oh + 300 - ft()), 10 < m)) {
            if ((Mc(o, s, Ra, !Sc), kt(o, 0, !0) !== 0)) break e;
            (sc = s),
              (o.timeoutHandle = af(
                Ag.bind(null, o, a, ma, uh, bj, s, Ra, po, Jo, Sc, f, "Throttled", -0, 0),
                m,
              ));
            break e;
          }
          Ag(o, a, ma, uh, bj, s, Ra, po, Jo, Sc, f, null, -0, 0);
        }
      }
      break;
    } while (!0);
    Sr(t);
  }
  function Ag(t, s, a, o, m, f, R, V, ue, we, Ve, $e, Te, Oe) {
    if (
      ((t.timeoutHandle = -1), ($e = s.subtreeFlags), $e & 8192 || ($e & 16785408) === 16785408)
    ) {
      ($e = {
        stylesheets: null,
        count: 0,
        imgCount: 0,
        imgBytes: 0,
        suspenseyImages: [],
        waitingForImages: !0,
        waitingForViewTransition: !1,
        unsuspend: Us,
      }),
        vg(s, f, $e);
      var Zt = (f & 62914560) === f ? oh - ft() : (f & 4194048) === f ? kg - ft() : 0;
      if (((Zt = NS($e, Zt)), Zt !== null)) {
        (sc = f),
          (t.cancelPendingCommit = Zt(
            Bg.bind(null, t, s, f, a, o, m, R, V, ue, Ve, $e, null, Te, Oe),
          )),
          Mc(t, f, R, !we);
        return;
      }
    }
    Bg(t, s, f, a, o, m, R, V, ue);
  }
  function Y1(t) {
    for (var s = t; ; ) {
      var a = s.tag;
      if (
        (a === 0 || a === 11 || a === 15) &&
        s.flags & 16384 &&
        ((a = s.updateQueue), a !== null && ((a = a.stores), a !== null))
      )
        for (var o = 0; o < a.length; o++) {
          var m = a[o],
            f = m.getSnapshot;
          m = m.value;
          try {
            if (!Ti(f(), m)) return !1;
          } catch {
            return !1;
          }
        }
      if (((a = s.child), s.subtreeFlags & 16384 && a !== null)) (a.return = s), (s = a);
      else {
        if (s === t) break;
        for (; s.sibling === null; ) {
          if (s.return === null || s.return === t) return !0;
          s = s.return;
        }
        (s.sibling.return = s.return), (s = s.sibling);
      }
    }
    return !0;
  }
  function Mc(t, s, a, o) {
    (s &= ~mj),
      (s &= ~po),
      (t.suspendedLanes |= s),
      (t.pingedLanes &= ~s),
      o && (t.warmLanes |= s),
      (o = t.expirationTimes);
    for (var m = s; 0 < m; ) {
      var f = 31 - pt(m),
        R = 1 << f;
      (o[f] = -1), (m &= ~R);
    }
    a !== 0 && Bs(t, a, s);
  }
  function hh() {
    return (Wn & 6) === 0 ? (_d(0), !1) : !0;
  }
  function vj() {
    if (un !== null) {
      if ($n === 0) var t = un.return;
      else (t = un), ($a = Ur = null), Bx(t), (Go = null), (Ed = 0), (t = un);
      for (; t !== null; ) ag(t.alternate, t), (t = t.return);
      un = null;
    }
  }
  function Xo(t, s) {
    var a = t.timeoutHandle;
    a !== -1 && ((t.timeoutHandle = -1), cS(a)),
      (a = t.cancelPendingCommit),
      a !== null && ((t.cancelPendingCommit = null), a()),
      (sc = 0),
      vj(),
      (hl = t),
      (un = a = da(t.current, null)),
      (mn = s),
      ($n = 0),
      (za = null),
      (Sc = !1),
      (Ko = ye(t, s)),
      (pj = !1),
      (Jo = Ra = mj = po = kc = Ql = 0),
      (ma = Xd = null),
      (bj = !1),
      (s & 8) !== 0 && (s |= s & 32);
    var o = t.entangledLanes;
    if (o !== 0)
      for (t = t.entanglements, o &= s; 0 < o; ) {
        var m = 31 - pt(o),
          f = 1 << m;
        (s |= t[m]), (o &= ~f);
      }
    return ((tc = s), La(), a);
  }
  function Dg(t, s) {
    (Es = null),
      (B.H = Wd),
      s === Ho || s === Gu
        ? ((s = Qm()), ($n = 3))
        : s === kx
          ? ((s = Qm()), ($n = 4))
          : ($n =
              s === _x
                ? 8
                : s !== null && typeof s == "object" && typeof s.then == "function"
                  ? 6
                  : 1),
      (za = s),
      un === null && ((Ql = 1), th(t, Ji(s, t.current)));
  }
  function Tg() {
    var t = Da.current;
    return t === null
      ? !0
      : (mn & 4194048) === mn
        ? Ha === null
        : (mn & 62914560) === mn || (mn & 536870912) !== 0
          ? t === Ha
          : !1;
  }
  function zg() {
    var t = B.H;
    return ((B.H = Wd), t === null ? Wd : t);
  }
  function Rg() {
    var t = B.A;
    return ((B.A = H1), t);
  }
  function xh() {
    (Ql = 4),
      Sc || ((mn & 4194048) !== mn && Da.current !== null) || (Ko = !0),
      ((kc & 134217727) === 0 && (po & 134217727) === 0) || hl === null || Mc(hl, mn, Ra, !1);
  }
  function Ij(t, s, a) {
    var o = Wn;
    Wn |= 2;
    var m = zg(),
      f = Rg();
    (hl !== t || mn !== s) && ((uh = null), Xo(t, s)), (s = !1);
    var R = Ql;
    e: do
      try {
        if ($n !== 0 && un !== null) {
          var V = un,
            ue = za;
          switch ($n) {
            case 8:
              vj(), (R = 6);
              break e;
            case 3:
            case 2:
            case 9:
            case 6:
              Da.current === null && (s = !0);
              var we = $n;
              if ((($n = 0), (za = null), $o(t, V, ue, we), a && Ko)) {
                R = 0;
                break e;
              }
              break;
            default:
              (we = $n), ($n = 0), (za = null), $o(t, V, ue, we);
          }
        }
        W1(), (R = Ql);
        break;
      } catch (Ve) {
        Dg(t, Ve);
      }
    while (!0);
    return (
      s && t.shellSuspendCounter++,
      ($a = Ur = null),
      (Wn = o),
      (B.H = m),
      (B.A = f),
      un === null && ((hl = null), (mn = 0), La()),
      R
    );
  }
  function W1() {
    for (; un !== null; ) Zg(un);
  }
  function F1(t, s) {
    var a = Wn;
    Wn |= 2;
    var o = zg(),
      m = Rg();
    hl !== t || mn !== s ? ((uh = null), (dh = ft() + 500), Xo(t, s)) : (Ko = ye(t, s));
    e: do
      try {
        if ($n !== 0 && un !== null) {
          s = un;
          var f = za;
          t: switch ($n) {
            case 1:
              ($n = 0), (za = null), $o(t, s, f, 1);
              break;
            case 2:
            case 9:
              if (Fm(f)) {
                ($n = 0), (za = null), Eg(s);
                break;
              }
              (s = function () {
                ($n !== 2 && $n !== 9) || hl !== t || ($n = 7), Sr(t);
              }),
                f.then(s, s);
              break e;
            case 3:
              $n = 7;
              break e;
            case 4:
              $n = 5;
              break e;
            case 7:
              Fm(f) ? (($n = 0), (za = null), Eg(s)) : (($n = 0), (za = null), $o(t, s, f, 7));
              break;
            case 5:
              var R = null;
              switch (un.tag) {
                case 26:
                  R = un.memoizedState;
                case 5:
                case 27:
                  var V = un;
                  if (R ? vf(R) : V.stateNode.complete) {
                    ($n = 0), (za = null);
                    var ue = V.sibling;
                    if (ue !== null) un = ue;
                    else {
                      var we = V.return;
                      we !== null ? ((un = we), jh(we)) : (un = null);
                    }
                    break t;
                  }
              }
              ($n = 0), (za = null), $o(t, s, f, 5);
              break;
            case 6:
              ($n = 0), (za = null), $o(t, s, f, 6);
              break;
            case 8:
              vj(), (Ql = 6);
              break e;
            default:
              throw Error(c(462));
          }
        }
        U1();
        break;
      } catch (Ve) {
        Dg(t, Ve);
      }
    while (!0);
    return (
      ($a = Ur = null),
      (B.H = o),
      (B.A = m),
      (Wn = a),
      un !== null ? 0 : ((hl = null), (mn = 0), La(), Ql)
    );
  }
  function U1() {
    for (; un !== null && !tt(); ) Zg(un);
  }
  function Zg(t) {
    var s = lg(t.alternate, t, tc);
    (t.memoizedProps = t.pendingProps), s === null ? jh(t) : (un = s);
  }
  function Eg(t) {
    var s = t,
      a = s.alternate;
    switch (s.tag) {
      case 15:
      case 0:
        s = $b(a, s, s.pendingProps, s.type, void 0, mn);
        break;
      case 11:
        s = $b(a, s, s.pendingProps, s.type.render, s.ref, mn);
        break;
      case 5:
        Bx(s);
      default:
        ag(a, s), (s = un = Po(s, tc)), (s = lg(a, s, tc));
    }
    (t.memoizedProps = t.pendingProps), s === null ? jh(t) : (un = s);
  }
  function $o(t, s, a, o) {
    ($a = Ur = null), Bx(s), (Go = null), (Ed = 0);
    var m = s.return;
    try {
      if (R1(t, m, s, a, mn)) {
        (Ql = 1), th(t, Ji(a, t.current)), (un = null);
        return;
      }
    } catch (f) {
      if (m !== null) throw ((un = m), f);
      (Ql = 1), th(t, Ji(a, t.current)), (un = null);
      return;
    }
    s.flags & 32768
      ? (dn || o === 1
          ? (t = !0)
          : Ko || (mn & 536870912) !== 0
            ? (t = !1)
            : ((Sc = t = !0),
              (o === 2 || o === 9 || o === 3 || o === 6) &&
                ((o = Da.current), o !== null && o.tag === 13 && (o.flags |= 16384))),
        Pg(s, t))
      : jh(s);
  }
  function jh(t) {
    var s = t;
    do {
      if ((s.flags & 32768) !== 0) {
        Pg(s, Sc);
        return;
      }
      t = s.return;
      var a = P1(s.alternate, s, tc);
      if (a !== null) {
        un = a;
        return;
      }
      if (((s = s.sibling), s !== null)) {
        un = s;
        return;
      }
      un = s = t;
    } while (s !== null);
    Ql === 0 && (Ql = 5);
  }
  function Pg(t, s) {
    do {
      var a = B1(t.alternate, t);
      if (a !== null) {
        (a.flags &= 32767), (un = a);
        return;
      }
      if (
        ((a = t.return),
        a !== null && ((a.flags |= 32768), (a.subtreeFlags = 0), (a.deletions = null)),
        !s && ((t = t.sibling), t !== null))
      ) {
        un = t;
        return;
      }
      un = t = a;
    } while (t !== null);
    (Ql = 6), (un = null);
  }
  function Bg(t, s, a, o, m, f, R, V, ue) {
    t.cancelPendingCommit = null;
    do ph();
    while (Ii !== 0);
    if ((Wn & 6) !== 0) throw Error(c(327));
    if (s !== null) {
      if (s === t.current) throw Error(c(177));
      if (
        ((f = s.lanes | s.childLanes),
        (f |= Li),
        cs(t, a, f, R, V, ue),
        t === hl && ((un = hl = null), (mn = 0)),
        (qo = s),
        (wc = t),
        (sc = a),
        (gj = f),
        (fj = m),
        (Ng = o),
        (s.subtreeFlags & 10256) !== 0 || (s.flags & 10256) !== 0
          ? ((t.callbackNode = null),
            (t.callbackPriority = 0),
            J1(ze, function () {
              return (Yg(), null);
            }))
          : ((t.callbackNode = null), (t.callbackPriority = 0)),
        (o = (s.flags & 13878) !== 0),
        (s.subtreeFlags & 13878) !== 0 || o)
      ) {
        (o = B.T), (B.T = null), (m = Y.p), (Y.p = 2), (R = Wn), (Wn |= 4);
        try {
          O1(t, s, a);
        } finally {
          (Wn = R), (Y.p = m), (B.T = o);
        }
      }
      (Ii = 1), Og(), Lg(), Hg();
    }
  }
  function Og() {
    if (Ii === 1) {
      Ii = 0;
      var t = wc,
        s = qo,
        a = (s.flags & 13878) !== 0;
      if ((s.subtreeFlags & 13878) !== 0 || a) {
        (a = B.T), (B.T = null);
        var o = Y.p;
        Y.p = 2;
        var m = Wn;
        Wn |= 4;
        try {
          gg(s, t);
          var f = Zj,
            R = uc(t.containerInfo),
            V = f.focusedElem,
            ue = f.selectionRange;
          if (R !== V && V && V.ownerDocument && zo(V.ownerDocument.documentElement, V)) {
            if (ue !== null && Xc(V)) {
              var we = ue.start,
                Ve = ue.end;
              if ((Ve === void 0 && (Ve = we), "selectionStart" in V))
                (V.selectionStart = we), (V.selectionEnd = Math.min(Ve, V.value.length));
              else {
                var $e = V.ownerDocument || document,
                  Te = ($e && $e.defaultView) || window;
                if (Te.getSelection) {
                  var Oe = Te.getSelection(),
                    Zt = V.textContent.length,
                    ss = Math.min(ue.start, Zt),
                    rl = ue.end === void 0 ? ss : Math.min(ue.end, Zt);
                  !Oe.extend && ss > rl && ((R = rl), (rl = ss), (ss = R));
                  var fe = qc(V, ss),
                    xe = qc(V, rl);
                  if (
                    fe &&
                    xe &&
                    (Oe.rangeCount !== 1 ||
                      Oe.anchorNode !== fe.node ||
                      Oe.anchorOffset !== fe.offset ||
                      Oe.focusNode !== xe.node ||
                      Oe.focusOffset !== xe.offset)
                  ) {
                    var Ne = $e.createRange();
                    Ne.setStart(fe.node, fe.offset),
                      Oe.removeAllRanges(),
                      ss > rl
                        ? (Oe.addRange(Ne), Oe.extend(xe.node, xe.offset))
                        : (Ne.setEnd(xe.node, xe.offset), Oe.addRange(Ne));
                  }
                }
              }
            }
            for ($e = [], Oe = V; (Oe = Oe.parentNode); )
              Oe.nodeType === 1 && $e.push({ element: Oe, left: Oe.scrollLeft, top: Oe.scrollTop });
            for (typeof V.focus == "function" && V.focus(), V = 0; V < $e.length; V++) {
              var qe = $e[V];
              (qe.element.scrollLeft = qe.left), (qe.element.scrollTop = qe.top);
            }
          }
          (wh = !!Rj), (Zj = Rj = null);
        } finally {
          (Wn = m), (Y.p = o), (B.T = a);
        }
      }
      (t.current = s), (Ii = 2);
    }
  }
  function Lg() {
    if (Ii === 2) {
      Ii = 0;
      var t = wc,
        s = qo,
        a = (s.flags & 8772) !== 0;
      if ((s.subtreeFlags & 8772) !== 0 || a) {
        (a = B.T), (B.T = null);
        var o = Y.p;
        Y.p = 2;
        var m = Wn;
        Wn |= 4;
        try {
          xg(t, s.alternate, s);
        } finally {
          (Wn = m), (Y.p = o), (B.T = a);
        }
      }
      Ii = 3;
    }
  }
  function Hg() {
    if (Ii === 4 || Ii === 3) {
      (Ii = 0), it();
      var t = wc,
        s = qo,
        a = sc,
        o = Ng;
      (s.subtreeFlags & 10256) !== 0 || (s.flags & 10256) !== 0
        ? (Ii = 5)
        : ((Ii = 0), (qo = wc = null), Gg(t, t.pendingLanes));
      var m = t.pendingLanes;
      if (
        (m === 0 && (Nc = null),
        Os(a),
        (s = s.stateNode),
        at && typeof at.onCommitFiberRoot == "function")
      )
        try {
          at.onCommitFiberRoot(et, s, void 0, (s.current.flags & 128) === 128);
        } catch {}
      if (o !== null) {
        (s = B.T), (m = Y.p), (Y.p = 2), (B.T = null);
        try {
          for (var f = t.onRecoverableError, R = 0; R < o.length; R++) {
            var V = o[R];
            f(V.value, { componentStack: V.stack });
          }
        } finally {
          (B.T = s), (Y.p = m);
        }
      }
      (sc & 3) !== 0 && ph(),
        Sr(t),
        (m = t.pendingLanes),
        (a & 261930) !== 0 && (m & 42) !== 0 ? (t === yj ? $d++ : (($d = 0), (yj = t))) : ($d = 0),
        _d(0);
    }
  }
  function Gg(t, s) {
    (t.pooledCacheLanes &= s) === 0 &&
      ((s = t.pooledCache), s != null && ((t.pooledCache = null), Rd(s)));
  }
  function ph() {
    return (Og(), Lg(), Hg(), Yg());
  }
  function Yg() {
    if (Ii !== 5) return !1;
    var t = wc,
      s = gj;
    gj = 0;
    var a = Os(sc),
      o = B.T,
      m = Y.p;
    try {
      (Y.p = 32 > a ? 32 : a), (B.T = null), (a = fj), (fj = null);
      var f = wc,
        R = sc;
      if (((Ii = 0), (qo = wc = null), (sc = 0), (Wn & 6) !== 0)) throw Error(c(331));
      var V = Wn;
      if (
        ((Wn |= 4),
        Cg(f.current),
        yg(f, f.current, R, a),
        (Wn = V),
        _d(0, !1),
        at && typeof at.onPostCommitFiberRoot == "function")
      )
        try {
          at.onPostCommitFiberRoot(et, f);
        } catch {}
      return !0;
    } finally {
      (Y.p = m), (B.T = o), Gg(t, s);
    }
  }
  function Wg(t, s, a) {
    (s = Ji(a, s)), (s = $x(t.stateNode, s, 2)), (t = yc(t, s, 2)), t !== null && (Jt(t, 2), Sr(t));
  }
  function _n(t, s, a) {
    if (t.tag === 3) Wg(t, t, a);
    else
      for (; s !== null; ) {
        if (s.tag === 3) {
          Wg(s, t, a);
          break;
        } else if (s.tag === 1) {
          var o = s.stateNode;
          if (
            typeof s.type.getDerivedStateFromError == "function" ||
            (typeof o.componentDidCatch == "function" && (Nc === null || !Nc.has(o)))
          ) {
            (t = Ji(a, t)),
              (a = Fb(2)),
              (o = yc(s, a, 2)),
              o !== null && (Ub(a, o, s, t), Jt(o, 2), Sr(o));
            break;
          }
        }
        s = s.return;
      }
  }
  function Cj(t, s, a) {
    var o = t.pingCache;
    if (o === null) {
      o = t.pingCache = new G1();
      var m = new Set();
      o.set(s, m);
    } else (m = o.get(s)), m === void 0 && ((m = new Set()), o.set(s, m));
    m.has(a) || ((pj = !0), m.add(a), (t = Q1.bind(null, t, s, a)), s.then(t, t));
  }
  function Q1(t, s, a) {
    var o = t.pingCache;
    o !== null && o.delete(s),
      (t.pingedLanes |= t.suspendedLanes & a),
      (t.warmLanes &= ~a),
      hl === t &&
        (mn & a) === a &&
        (Ql === 4 || (Ql === 3 && (mn & 62914560) === mn && 300 > ft() - oh)
          ? (Wn & 2) === 0 && Xo(t, 0)
          : (mj |= a),
        Jo === mn && (Jo = 0)),
      Sr(t);
  }
  function Fg(t, s) {
    s === 0 && (s = dt()), (t = mr(t, s)), t !== null && (Jt(t, s), Sr(t));
  }
  function V1(t) {
    var s = t.memoizedState,
      a = 0;
    s !== null && (a = s.retryLane), Fg(t, a);
  }
  function K1(t, s) {
    var a = 0;
    switch (t.tag) {
      case 31:
      case 13:
        var o = t.stateNode,
          m = t.memoizedState;
        m !== null && (a = m.retryLane);
        break;
      case 19:
        o = t.stateNode;
        break;
      case 22:
        o = t.stateNode._retryCache;
        break;
      default:
        throw Error(c(314));
    }
    o !== null && o.delete(s), Fg(t, a);
  }
  function J1(t, s) {
    return lt(t, s);
  }
  var mh = null,
    _o = null,
    Sj = !1,
    bh = !1,
    kj = !1,
    Ac = 0;
  function Sr(t) {
    t !== _o && t.next === null && (_o === null ? (mh = _o = t) : (_o = _o.next = t)),
      (bh = !0),
      Sj || ((Sj = !0), X1());
  }
  function _d(t, s) {
    if (!kj && bh) {
      kj = !0;
      do
        for (var a = !1, o = mh; o !== null; ) {
          if (t !== 0) {
            var m = o.pendingLanes;
            if (m === 0) var f = 0;
            else {
              var R = o.suspendedLanes,
                V = o.pingedLanes;
              (f = (1 << (31 - pt(42 | t) + 1)) - 1),
                (f &= m & ~(R & ~V)),
                (f = f & 201326741 ? (f & 201326741) | 1 : f ? f | 2 : 0);
            }
            f !== 0 && ((a = !0), Kg(o, f));
          } else
            (f = mn),
              (f = kt(
                o,
                o === hl ? f : 0,
                o.cancelPendingCommit !== null || o.timeoutHandle !== -1,
              )),
              (f & 3) === 0 || ye(o, f) || ((a = !0), Kg(o, f));
          o = o.next;
        }
      while (a);
      kj = !1;
    }
  }
  function q1() {
    Ug();
  }
  function Ug() {
    bh = Sj = !1;
    var t = 0;
    Ac !== 0 && rS() && (t = Ac);
    for (var s = ft(), a = null, o = mh; o !== null; ) {
      var m = o.next,
        f = Qg(o, s);
      f === 0
        ? ((o.next = null), a === null ? (mh = m) : (a.next = m), m === null && (_o = a))
        : ((a = o), (t !== 0 || (f & 3) !== 0) && (bh = !0)),
        (o = m);
    }
    (Ii !== 0 && Ii !== 5) || _d(t), Ac !== 0 && (Ac = 0);
  }
  function Qg(t, s) {
    for (
      var a = t.suspendedLanes,
        o = t.pingedLanes,
        m = t.expirationTimes,
        f = t.pendingLanes & -62914561;
      0 < f;
    ) {
      var R = 31 - pt(f),
        V = 1 << R,
        ue = m[R];
      ue === -1
        ? ((V & a) === 0 || (V & o) !== 0) && (m[R] = ot(V, s))
        : ue <= s && (t.expiredLanes |= V),
        (f &= ~V);
    }
    if (
      ((s = hl),
      (a = mn),
      (a = kt(t, t === s ? a : 0, t.cancelPendingCommit !== null || t.timeoutHandle !== -1)),
      (o = t.callbackNode),
      a === 0 || (t === s && ($n === 2 || $n === 9)) || t.cancelPendingCommit !== null)
    )
      return (o !== null && o !== null && Me(o), (t.callbackNode = null), (t.callbackPriority = 0));
    if ((a & 3) === 0 || ye(t, a)) {
      if (((s = a & -a), s === t.callbackPriority)) return s;
      switch ((o !== null && Me(o), Os(a))) {
        case 2:
        case 8:
          a = Mt;
          break;
        case 32:
          a = ze;
          break;
        case 268435456:
          a = gt;
          break;
        default:
          a = ze;
      }
      return (
        (o = Vg.bind(null, t)), (a = lt(a, o)), (t.callbackPriority = s), (t.callbackNode = a), s
      );
    }
    return (
      o !== null && o !== null && Me(o), (t.callbackPriority = 2), (t.callbackNode = null), 2
    );
  }
  function Vg(t, s) {
    if (Ii !== 0 && Ii !== 5) return ((t.callbackNode = null), (t.callbackPriority = 0), null);
    var a = t.callbackNode;
    if (ph() && t.callbackNode !== a) return null;
    var o = mn;
    return (
      (o = kt(t, t === hl ? o : 0, t.cancelPendingCommit !== null || t.timeoutHandle !== -1)),
      o === 0
        ? null
        : (Mg(t, o, s),
          Qg(t, ft()),
          t.callbackNode != null && t.callbackNode === a ? Vg.bind(null, t) : null)
    );
  }
  function Kg(t, s) {
    if (ph()) return null;
    Mg(t, s, !0);
  }
  function X1() {
    oS(function () {
      (Wn & 6) !== 0 ? lt(Dt, q1) : Ug();
    });
  }
  function Nj() {
    if (Ac === 0) {
      var t = Oo;
      t === 0 && ((t = Ie), (Ie <<= 1), (Ie & 261888) === 0 && (Ie = 256)), (Ac = t);
    }
    return Ac;
  }
  function Jg(t) {
    return t == null || typeof t == "symbol" || typeof t == "boolean"
      ? null
      : typeof t == "function"
        ? t
        : Cn("" + t);
  }
  function qg(t, s) {
    var a = s.ownerDocument.createElement("input");
    return (
      (a.name = s.name),
      (a.value = s.value),
      t.id && a.setAttribute("form", t.id),
      s.parentNode.insertBefore(a, s),
      (t = new FormData(t)),
      a.parentNode.removeChild(a),
      t
    );
  }
  function $1(t, s, a, o, m) {
    if (s === "submit" && a && a.stateNode === m) {
      var f = Jg((m[es] || null).action),
        R = o.submitter;
      R &&
        ((s = (s = R[es] || null) ? Jg(s.formAction) : R.getAttribute("formAction")),
        s !== null && ((f = s), (R = null)));
      var V = new jl("action", "action", null, o, m);
      t.push({
        event: V,
        listeners: [
          {
            instance: null,
            listener: function () {
              if (o.defaultPrevented) {
                if (Ac !== 0) {
                  var ue = R ? qg(m, R) : new FormData(m);
                  Qx(a, { pending: !0, data: ue, method: m.method, action: f }, null, ue);
                }
              } else
                typeof f == "function" &&
                  (V.preventDefault(),
                  (ue = R ? qg(m, R) : new FormData(m)),
                  Qx(a, { pending: !0, data: ue, method: m.method, action: f }, f, ue));
            },
            currentTarget: m,
          },
        ],
      });
    }
  }
  for (var wj = 0; wj < Lr.length; wj++) {
    var Mj = Lr[wj],
      _1 = Mj.toLowerCase(),
      eS = Mj[0].toUpperCase() + Mj.slice(1);
    _(_1, "on" + eS);
  }
  _(Ro, "onAnimationEnd"),
    _(Ka, "onAnimationIteration"),
    _(eo, "onAnimationStart"),
    _("dblclick", "onDoubleClick"),
    _("focusin", "onFocus"),
    _("focusout", "onBlur"),
    _(Zo, "onTransitionRun"),
    _(ll, "onTransitionStart"),
    _(to, "onTransitionCancel"),
    _(ca, "onTransitionEnd"),
    xs("onMouseEnter", ["mouseout", "mouseover"]),
    xs("onMouseLeave", ["mouseout", "mouseover"]),
    xs("onPointerEnter", ["pointerout", "pointerover"]),
    xs("onPointerLeave", ["pointerout", "pointerover"]),
    _s("onChange", "change click focusin focusout input keydown keyup selectionchange".split(" ")),
    _s(
      "onSelect",
      "focusout contextmenu dragend focusin keydown keyup mousedown mouseup selectionchange".split(
        " ",
      ),
    ),
    _s("onBeforeInput", ["compositionend", "keypress", "textInput", "paste"]),
    _s("onCompositionEnd", "compositionend focusout keydown keypress keyup mousedown".split(" ")),
    _s(
      "onCompositionStart",
      "compositionstart focusout keydown keypress keyup mousedown".split(" "),
    ),
    _s(
      "onCompositionUpdate",
      "compositionupdate focusout keydown keypress keyup mousedown".split(" "),
    );
  var eu =
      "abort canplay canplaythrough durationchange emptied encrypted ended error loadeddata loadedmetadata loadstart pause play playing progress ratechange resize seeked seeking stalled suspend timeupdate volumechange waiting".split(
        " ",
      ),
    tS = new Set(
      "beforetoggle cancel close invalid load scroll scrollend toggle".split(" ").concat(eu),
    );
  function Xg(t, s) {
    s = (s & 4) !== 0;
    for (var a = 0; a < t.length; a++) {
      var o = t[a],
        m = o.event;
      o = o.listeners;
      e: {
        var f = void 0;
        if (s)
          for (var R = o.length - 1; 0 <= R; R--) {
            var V = o[R],
              ue = V.instance,
              we = V.currentTarget;
            if (((V = V.listener), ue !== f && m.isPropagationStopped())) break e;
            (f = V), (m.currentTarget = we);
            try {
              f(m);
            } catch (Ve) {
              wt(Ve);
            }
            (m.currentTarget = null), (f = ue);
          }
        else
          for (R = 0; R < o.length; R++) {
            if (
              ((V = o[R]),
              (ue = V.instance),
              (we = V.currentTarget),
              (V = V.listener),
              ue !== f && m.isPropagationStopped())
            )
              break e;
            (f = V), (m.currentTarget = we);
            try {
              f(m);
            } catch (Ve) {
              wt(Ve);
            }
            (m.currentTarget = null), (f = ue);
          }
      }
    }
  }
  function hn(t, s) {
    var a = s[fs];
    a === void 0 && (a = s[fs] = new Set());
    var o = t + "__bubble";
    a.has(o) || ($g(s, t, 2, !1), a.add(o));
  }
  function Aj(t, s, a) {
    var o = 0;
    s && (o |= 4), $g(a, t, o, s);
  }
  var gh = "_reactListening" + Math.random().toString(36).slice(2);
  function Dj(t) {
    if (!t[gh]) {
      (t[gh] = !0),
        vs.forEach(function (a) {
          a !== "selectionchange" && (tS.has(a) || Aj(a, !1, t), Aj(a, !0, t));
        });
      var s = t.nodeType === 9 ? t : t.ownerDocument;
      s === null || s[gh] || ((s[gh] = !0), Aj("selectionchange", !1, s));
    }
  }
  function $g(t, s, a, o) {
    switch (Mf(s)) {
      case 2:
        var m = AS;
        break;
      case 8:
        m = DS;
        break;
      default:
        m = Uj;
    }
    (a = m.bind(null, s, a, t)),
      (m = void 0),
      !Zs || (s !== "touchstart" && s !== "touchmove" && s !== "wheel") || (m = !0),
      o
        ? m !== void 0
          ? t.addEventListener(s, a, { capture: !0, passive: m })
          : t.addEventListener(s, a, !0)
        : m !== void 0
          ? t.addEventListener(s, a, { passive: m })
          : t.addEventListener(s, a, !1);
  }
  function Tj(t, s, a, o, m) {
    var f = o;
    if ((s & 1) === 0 && (s & 2) === 0 && o !== null)
      e: for (;;) {
        if (o === null) return;
        var R = o.tag;
        if (R === 3 || R === 4) {
          var V = o.stateNode.containerInfo;
          if (V === m) break;
          if (R === 4)
            for (R = o.return; R !== null; ) {
              var ue = R.tag;
              if ((ue === 3 || ue === 4) && R.stateNode.containerInfo === m) return;
              R = R.return;
            }
          for (; V !== null; ) {
            if (((R = Qt(V)), R === null)) return;
            if (((ue = R.tag), ue === 5 || ue === 6 || ue === 26 || ue === 27)) {
              o = f = R;
              continue e;
            }
            V = V.parentNode;
          }
        }
        o = o.return;
      }
    xl(function () {
      var we = f,
        Ve = Dn(a),
        $e = [];
      e: {
        var Te = Or.get(t);
        if (Te !== void 0) {
          var Oe = jl,
            Zt = t;
          switch (t) {
            case "keypress":
              if (Xs(a) === 0) break e;
            case "keydown":
            case "keyup":
              Oe = En;
              break;
            case "focusin":
              (Zt = "focus"), (Oe = Vt);
              break;
            case "focusout":
              (Zt = "blur"), (Oe = Vt);
              break;
            case "beforeblur":
            case "afterblur":
              Oe = Vt;
              break;
            case "click":
              if (a.button === 2) break e;
            case "auxclick":
            case "dblclick":
            case "mousedown":
            case "mousemove":
            case "mouseup":
            case "mouseout":
            case "mouseover":
            case "contextmenu":
              Oe = Ss;
              break;
            case "drag":
            case "dragend":
            case "dragenter":
            case "dragexit":
            case "dragleave":
            case "dragover":
            case "dragstart":
            case "drop":
              Oe = ol;
              break;
            case "touchcancel":
            case "touchend":
            case "touchmove":
            case "touchstart":
              Oe = xt;
              break;
            case Ro:
            case Ka:
            case eo:
              Oe = Al;
              break;
            case ca:
              Oe = Qn;
              break;
            case "scroll":
            case "scrollend":
              Oe = $l;
              break;
            case "wheel":
              Oe = yi;
              break;
            case "copy":
            case "cut":
            case "paste":
              Oe = nl;
              break;
            case "gotpointercapture":
            case "lostpointercapture":
            case "pointercancel":
            case "pointerdown":
            case "pointermove":
            case "pointerout":
            case "pointerover":
            case "pointerup":
              Oe = G;
              break;
            case "toggle":
            case "beforetoggle":
              Oe = fl;
          }
          var ss = (s & 4) !== 0,
            rl = !ss && (t === "scroll" || t === "scrollend"),
            fe = ss ? (Te !== null ? Te + "Capture" : null) : Te;
          ss = [];
          for (var xe = we, Ne; xe !== null; ) {
            var qe = xe;
            if (
              ((Ne = qe.stateNode),
              (qe = qe.tag),
              (qe !== 5 && qe !== 26 && qe !== 27) ||
                Ne === null ||
                fe === null ||
                ((qe = Js(xe, fe)), qe != null && ss.push(tu(xe, qe, Ne))),
              rl)
            )
              break;
            xe = xe.return;
          }
          0 < ss.length &&
            ((Te = new Oe(Te, Zt, null, a, Ve)), $e.push({ event: Te, listeners: ss }));
        }
      }
      if ((s & 7) === 0) {
        e: {
          if (
            ((Te = t === "mouseover" || t === "pointerover"),
            (Oe = t === "mouseout" || t === "pointerout"),
            Te && a !== Ln && (Zt = a.relatedTarget || a.fromElement) && (Qt(Zt) || Zt[zs]))
          )
            break e;
          if (
            (Oe || Te) &&
            ((Te =
              Ve.window === Ve
                ? Ve
                : (Te = Ve.ownerDocument)
                  ? Te.defaultView || Te.parentWindow
                  : window),
            Oe
              ? ((Zt = a.relatedTarget || a.toElement),
                (Oe = we),
                (Zt = Zt ? Qt(Zt) : null),
                Zt !== null &&
                  ((rl = d(Zt)), (ss = Zt.tag), Zt !== rl || (ss !== 5 && ss !== 27 && ss !== 6)) &&
                  (Zt = null))
              : ((Oe = null), (Zt = we)),
            Oe !== Zt)
          ) {
            if (
              ((ss = Ss),
              (qe = "onMouseLeave"),
              (fe = "onMouseEnter"),
              (xe = "mouse"),
              (t === "pointerout" || t === "pointerover") &&
                ((ss = G), (qe = "onPointerLeave"), (fe = "onPointerEnter"), (xe = "pointer")),
              (rl = Oe == null ? Te : ht(Oe)),
              (Ne = Zt == null ? Te : ht(Zt)),
              (Te = new ss(qe, xe + "leave", Oe, a, Ve)),
              (Te.target = rl),
              (Te.relatedTarget = Ne),
              (qe = null),
              Qt(Ve) === we &&
                ((ss = new ss(fe, xe + "enter", Zt, a, Ve)),
                (ss.target = Ne),
                (ss.relatedTarget = rl),
                (qe = ss)),
              (rl = qe),
              Oe && Zt)
            )
              t: {
                for (ss = sS, fe = Oe, xe = Zt, Ne = 0, qe = fe; qe; qe = ss(qe)) Ne++;
                qe = 0;
                for (var Kt = xe; Kt; Kt = ss(Kt)) qe++;
                for (; 0 < Ne - qe; ) (fe = ss(fe)), Ne--;
                for (; 0 < qe - Ne; ) (xe = ss(xe)), qe--;
                for (; Ne--; ) {
                  if (fe === xe || (xe !== null && fe === xe.alternate)) {
                    ss = fe;
                    break t;
                  }
                  (fe = ss(fe)), (xe = ss(xe));
                }
                ss = null;
              }
            else ss = null;
            Oe !== null && _g($e, Te, Oe, ss, !1),
              Zt !== null && rl !== null && _g($e, rl, Zt, ss, !0);
          }
        }
        e: {
          if (
            ((Te = we ? ht(we) : window),
            (Oe = Te.nodeName && Te.nodeName.toLowerCase()),
            Oe === "select" || (Oe === "input" && Te.type === "file"))
          )
            var Pn = Ki;
          else if (aa(Te))
            if (te) Pn = Nd;
            else {
              Pn = on;
              var Ht = $s;
            }
          else
            (Oe = Te.nodeName),
              !Oe || Oe.toLowerCase() !== "input" || (Te.type !== "checkbox" && Te.type !== "radio")
                ? we && Pt(we.elementType) && (Pn = Ki)
                : (Pn = hr);
          if (Pn && (Pn = Pn(t, we))) {
            Di($e, Pn, a, Ve);
            break e;
          }
          Ht && Ht(t, Te, we),
            t === "focusout" &&
              we &&
              Te.type === "number" &&
              we.memoizedProps.value != null &&
              cl(Te, "number", Te.value);
        }
        switch (((Ht = we ? ht(we) : window), t)) {
          case "focusin":
            (aa(Ht) || Ht.contentEditable === "true") && ((xr = Ht), (jr = we), (Pr = null));
            break;
          case "focusout":
            Pr = jr = xr = null;
            break;
          case "mousedown":
            Br = !0;
            break;
          case "contextmenu":
          case "mouseup":
          case "dragend":
            (Br = !1), Ba($e, a, Ve);
            break;
          case "selectionchange":
            if ($c) break;
          case "keydown":
          case "keyup":
            Ba($e, a, Ve);
        }
        var Gs;
        if (vn)
          e: {
            switch (t) {
              case "compositionstart":
                var bn = "onCompositionStart";
                break e;
              case "compositionend":
                bn = "onCompositionEnd";
                break e;
              case "compositionupdate":
                bn = "onCompositionUpdate";
                break e;
            }
            bn = void 0;
          }
        else
          K
            ? Na(t, a) && (bn = "onCompositionEnd")
            : t === "keydown" && a.keyCode === 229 && (bn = "onCompositionStart");
        bn &&
          (la &&
            a.locale !== "ko" &&
            (K || bn !== "onCompositionStart"
              ? bn === "onCompositionEnd" && K && (Gs = Xt())
              : ((cn = Ve), (Un = "value" in cn ? cn.value : cn.textContent), (K = !0))),
          (Ht = fh(we, bn)),
          0 < Ht.length &&
            ((bn = new Dl(bn, t, null, a, Ve)),
            $e.push({ event: bn, listeners: Ht }),
            Gs ? (bn.data = Gs) : ((Gs = Qi(a)), Gs !== null && (bn.data = Gs)))),
          (Gs = Pa ? Ae(t, a) : vt(t, a)) &&
            ((bn = fh(we, "onBeforeInput")),
            0 < bn.length &&
              ((Ht = new Dl("onBeforeInput", "beforeinput", null, a, Ve)),
              $e.push({ event: Ht, listeners: bn }),
              (Ht.data = Gs))),
          $1($e, t, we, a, Ve);
      }
      Xg($e, s);
    });
  }
  function tu(t, s, a) {
    return { instance: t, listener: s, currentTarget: a };
  }
  function fh(t, s) {
    for (var a = s + "Capture", o = []; t !== null; ) {
      var m = t,
        f = m.stateNode;
      if (
        ((m = m.tag),
        (m !== 5 && m !== 26 && m !== 27) ||
          f === null ||
          ((m = Js(t, a)),
          m != null && o.unshift(tu(t, m, f)),
          (m = Js(t, s)),
          m != null && o.push(tu(t, m, f))),
        t.tag === 3)
      )
        return o;
      t = t.return;
    }
    return [];
  }
  function sS(t) {
    if (t === null) return null;
    do t = t.return;
    while (t && t.tag !== 5 && t.tag !== 27);
    return t || null;
  }
  function _g(t, s, a, o, m) {
    for (var f = s._reactName, R = []; a !== null && a !== o; ) {
      var V = a,
        ue = V.alternate,
        we = V.stateNode;
      if (((V = V.tag), ue !== null && ue === o)) break;
      (V !== 5 && V !== 26 && V !== 27) ||
        we === null ||
        ((ue = we),
        m
          ? ((we = Js(a, f)), we != null && R.unshift(tu(a, we, ue)))
          : m || ((we = Js(a, f)), we != null && R.push(tu(a, we, ue)))),
        (a = a.return);
    }
    R.length !== 0 && t.push({ event: s, listeners: R });
  }
  var nS = /\r\n?/g,
    lS = /\u0000|\uFFFD/g;
  function ef(t) {
    return (typeof t == "string" ? t : "" + t)
      .replace(
        nS,
        `
`,
      )
      .replace(lS, "");
  }
  function tf(t, s) {
    return ((s = ef(s)), ef(t) === s);
  }
  function al(t, s, a, o, m, f) {
    switch (a) {
      case "children":
        typeof o == "string"
          ? s === "body" || (s === "textarea" && o === "") || Fs(t, o)
          : (typeof o == "number" || typeof o == "bigint") && s !== "body" && Fs(t, "" + o);
        break;
      case "className":
        Ws(t, "class", o);
        break;
      case "tabIndex":
        Ws(t, "tabindex", o);
        break;
      case "dir":
      case "role":
      case "viewBox":
      case "width":
      case "height":
        Ws(t, a, o);
        break;
      case "style":
        rt(t, o, f);
        break;
      case "data":
        if (s !== "object") {
          Ws(t, "data", o);
          break;
        }
      case "src":
      case "href":
        if (o === "" && (s !== "a" || a !== "href")) {
          t.removeAttribute(a);
          break;
        }
        if (o == null || typeof o == "function" || typeof o == "symbol" || typeof o == "boolean") {
          t.removeAttribute(a);
          break;
        }
        (o = Cn("" + o)), t.setAttribute(a, o);
        break;
      case "action":
      case "formAction":
        if (typeof o == "function") {
          t.setAttribute(
            a,
            "javascript:throw new Error('A React form was unexpectedly submitted. If you called form.submit() manually, consider using form.requestSubmit() instead. If you\\'re trying to use event.stopPropagation() in a submit event handler, consider also calling event.preventDefault().')",
          );
          break;
        } else
          typeof f == "function" &&
            (a === "formAction"
              ? (s !== "input" && al(t, s, "name", m.name, m, null),
                al(t, s, "formEncType", m.formEncType, m, null),
                al(t, s, "formMethod", m.formMethod, m, null),
                al(t, s, "formTarget", m.formTarget, m, null))
              : (al(t, s, "encType", m.encType, m, null),
                al(t, s, "method", m.method, m, null),
                al(t, s, "target", m.target, m, null)));
        if (o == null || typeof o == "symbol" || typeof o == "boolean") {
          t.removeAttribute(a);
          break;
        }
        (o = Cn("" + o)), t.setAttribute(a, o);
        break;
      case "onClick":
        o != null && (t.onclick = Us);
        break;
      case "onScroll":
        o != null && hn("scroll", t);
        break;
      case "onScrollEnd":
        o != null && hn("scrollend", t);
        break;
      case "dangerouslySetInnerHTML":
        if (o != null) {
          if (typeof o != "object" || !("__html" in o)) throw Error(c(61));
          if (((a = o.__html), a != null)) {
            if (m.children != null) throw Error(c(60));
            t.innerHTML = a;
          }
        }
        break;
      case "multiple":
        t.multiple = o && typeof o != "function" && typeof o != "symbol";
        break;
      case "muted":
        t.muted = o && typeof o != "function" && typeof o != "symbol";
        break;
      case "suppressContentEditableWarning":
      case "suppressHydrationWarning":
      case "defaultValue":
      case "defaultChecked":
      case "innerHTML":
      case "ref":
        break;
      case "autoFocus":
        break;
      case "xlinkHref":
        if (o == null || typeof o == "function" || typeof o == "boolean" || typeof o == "symbol") {
          t.removeAttribute("xlink:href");
          break;
        }
        (a = Cn("" + o)), t.setAttributeNS("http://www.w3.org/1999/xlink", "xlink:href", a);
        break;
      case "contentEditable":
      case "spellCheck":
      case "draggable":
      case "value":
      case "autoReverse":
      case "externalResourcesRequired":
      case "focusable":
      case "preserveAlpha":
        o != null && typeof o != "function" && typeof o != "symbol"
          ? t.setAttribute(a, "" + o)
          : t.removeAttribute(a);
        break;
      case "inert":
      case "allowFullScreen":
      case "async":
      case "autoPlay":
      case "controls":
      case "default":
      case "defer":
      case "disabled":
      case "disablePictureInPicture":
      case "disableRemotePlayback":
      case "formNoValidate":
      case "hidden":
      case "loop":
      case "noModule":
      case "noValidate":
      case "open":
      case "playsInline":
      case "readOnly":
      case "required":
      case "reversed":
      case "scoped":
      case "seamless":
      case "itemScope":
        o && typeof o != "function" && typeof o != "symbol"
          ? t.setAttribute(a, "")
          : t.removeAttribute(a);
        break;
      case "capture":
      case "download":
        o === !0
          ? t.setAttribute(a, "")
          : o !== !1 && o != null && typeof o != "function" && typeof o != "symbol"
            ? t.setAttribute(a, o)
            : t.removeAttribute(a);
        break;
      case "cols":
      case "rows":
      case "size":
      case "span":
        o != null && typeof o != "function" && typeof o != "symbol" && !isNaN(o) && 1 <= o
          ? t.setAttribute(a, o)
          : t.removeAttribute(a);
        break;
      case "rowSpan":
      case "start":
        o == null || typeof o == "function" || typeof o == "symbol" || isNaN(o)
          ? t.removeAttribute(a)
          : t.setAttribute(a, o);
        break;
      case "popover":
        hn("beforetoggle", t), hn("toggle", t), tn(t, "popover", o);
        break;
      case "xlinkActuate":
        ln(t, "http://www.w3.org/1999/xlink", "xlink:actuate", o);
        break;
      case "xlinkArcrole":
        ln(t, "http://www.w3.org/1999/xlink", "xlink:arcrole", o);
        break;
      case "xlinkRole":
        ln(t, "http://www.w3.org/1999/xlink", "xlink:role", o);
        break;
      case "xlinkShow":
        ln(t, "http://www.w3.org/1999/xlink", "xlink:show", o);
        break;
      case "xlinkTitle":
        ln(t, "http://www.w3.org/1999/xlink", "xlink:title", o);
        break;
      case "xlinkType":
        ln(t, "http://www.w3.org/1999/xlink", "xlink:type", o);
        break;
      case "xmlBase":
        ln(t, "http://www.w3.org/XML/1998/namespace", "xml:base", o);
        break;
      case "xmlLang":
        ln(t, "http://www.w3.org/XML/1998/namespace", "xml:lang", o);
        break;
      case "xmlSpace":
        ln(t, "http://www.w3.org/XML/1998/namespace", "xml:space", o);
        break;
      case "is":
        tn(t, "is", o);
        break;
      case "innerText":
      case "textContent":
        break;
      default:
        (!(2 < a.length) || (a[0] !== "o" && a[0] !== "O") || (a[1] !== "n" && a[1] !== "N")) &&
          ((a = sl.get(a) || a), tn(t, a, o));
    }
  }
  function zj(t, s, a, o, m, f) {
    switch (a) {
      case "style":
        rt(t, o, f);
        break;
      case "dangerouslySetInnerHTML":
        if (o != null) {
          if (typeof o != "object" || !("__html" in o)) throw Error(c(61));
          if (((a = o.__html), a != null)) {
            if (m.children != null) throw Error(c(60));
            t.innerHTML = a;
          }
        }
        break;
      case "children":
        typeof o == "string"
          ? Fs(t, o)
          : (typeof o == "number" || typeof o == "bigint") && Fs(t, "" + o);
        break;
      case "onScroll":
        o != null && hn("scroll", t);
        break;
      case "onScrollEnd":
        o != null && hn("scrollend", t);
        break;
      case "onClick":
        o != null && (t.onclick = Us);
        break;
      case "suppressContentEditableWarning":
      case "suppressHydrationWarning":
      case "innerHTML":
      case "ref":
        break;
      case "innerText":
      case "textContent":
        break;
      default:
        if (!Mn.hasOwnProperty(a))
          e: {
            if (
              a[0] === "o" &&
              a[1] === "n" &&
              ((m = a.endsWith("Capture")),
              (s = a.slice(2, m ? a.length - 7 : void 0)),
              (f = t[es] || null),
              (f = f != null ? f[a] : null),
              typeof f == "function" && t.removeEventListener(s, f, m),
              typeof o == "function")
            ) {
              typeof f != "function" &&
                f !== null &&
                (a in t ? (t[a] = null) : t.hasAttribute(a) && t.removeAttribute(a)),
                t.addEventListener(s, o, m);
              break e;
            }
            a in t ? (t[a] = o) : o === !0 ? t.setAttribute(a, "") : tn(t, a, o);
          }
    }
  }
  function Zi(t, s, a) {
    switch (s) {
      case "div":
      case "span":
      case "svg":
      case "path":
      case "a":
      case "g":
      case "p":
      case "li":
        break;
      case "img":
        hn("error", t), hn("load", t);
        var o = !1,
          m = !1,
          f;
        for (f in a)
          if (a.hasOwnProperty(f)) {
            var R = a[f];
            if (R != null)
              switch (f) {
                case "src":
                  o = !0;
                  break;
                case "srcSet":
                  m = !0;
                  break;
                case "children":
                case "dangerouslySetInnerHTML":
                  throw Error(c(137, s));
                default:
                  al(t, s, f, R, a, null);
              }
          }
        m && al(t, s, "srcSet", a.srcSet, a, null), o && al(t, s, "src", a.src, a, null);
        return;
      case "input":
        hn("invalid", t);
        var V = (f = R = m = null),
          ue = null,
          we = null;
        for (o in a)
          if (a.hasOwnProperty(o)) {
            var Ve = a[o];
            if (Ve != null)
              switch (o) {
                case "name":
                  m = Ve;
                  break;
                case "type":
                  R = Ve;
                  break;
                case "checked":
                  ue = Ve;
                  break;
                case "defaultChecked":
                  we = Ve;
                  break;
                case "value":
                  f = Ve;
                  break;
                case "defaultValue":
                  V = Ve;
                  break;
                case "children":
                case "dangerouslySetInnerHTML":
                  if (Ve != null) throw Error(c(137, s));
                  break;
                default:
                  al(t, s, o, Ve, a, null);
              }
          }
        Rn(t, f, V, ue, we, R, m, !1);
        return;
      case "select":
        hn("invalid", t), (o = R = f = null);
        for (m in a)
          if (a.hasOwnProperty(m) && ((V = a[m]), V != null))
            switch (m) {
              case "value":
                f = V;
                break;
              case "defaultValue":
                R = V;
                break;
              case "multiple":
                o = V;
              default:
                al(t, s, m, V, a, null);
            }
        (s = f),
          (a = R),
          (t.multiple = !!o),
          s != null ? An(t, !!o, s, !1) : a != null && An(t, !!o, a, !0);
        return;
      case "textarea":
        hn("invalid", t), (f = m = o = null);
        for (R in a)
          if (a.hasOwnProperty(R) && ((V = a[R]), V != null))
            switch (R) {
              case "value":
                o = V;
                break;
              case "defaultValue":
                m = V;
                break;
              case "children":
                f = V;
                break;
              case "dangerouslySetInnerHTML":
                if (V != null) throw Error(c(91));
                break;
              default:
                al(t, s, R, V, a, null);
            }
        gi(t, o, m, f);
        return;
      case "option":
        for (ue in a)
          if (a.hasOwnProperty(ue) && ((o = a[ue]), o != null))
            switch (ue) {
              case "selected":
                t.selected = o && typeof o != "function" && typeof o != "symbol";
                break;
              default:
                al(t, s, ue, o, a, null);
            }
        return;
      case "dialog":
        hn("beforetoggle", t), hn("toggle", t), hn("cancel", t), hn("close", t);
        break;
      case "iframe":
      case "object":
        hn("load", t);
        break;
      case "video":
      case "audio":
        for (o = 0; o < eu.length; o++) hn(eu[o], t);
        break;
      case "image":
        hn("error", t), hn("load", t);
        break;
      case "details":
        hn("toggle", t);
        break;
      case "embed":
      case "source":
      case "link":
        hn("error", t), hn("load", t);
      case "area":
      case "base":
      case "br":
      case "col":
      case "hr":
      case "keygen":
      case "meta":
      case "param":
      case "track":
      case "wbr":
      case "menuitem":
        for (we in a)
          if (a.hasOwnProperty(we) && ((o = a[we]), o != null))
            switch (we) {
              case "children":
              case "dangerouslySetInnerHTML":
                throw Error(c(137, s));
              default:
                al(t, s, we, o, a, null);
            }
        return;
      default:
        if (Pt(s)) {
          for (Ve in a)
            a.hasOwnProperty(Ve) && ((o = a[Ve]), o !== void 0 && zj(t, s, Ve, o, a, void 0));
          return;
        }
    }
    for (V in a) a.hasOwnProperty(V) && ((o = a[V]), o != null && al(t, s, V, o, a, null));
  }
  function iS(t, s, a, o) {
    switch (s) {
      case "div":
      case "span":
      case "svg":
      case "path":
      case "a":
      case "g":
      case "p":
      case "li":
        break;
      case "input":
        var m = null,
          f = null,
          R = null,
          V = null,
          ue = null,
          we = null,
          Ve = null;
        for (Oe in a) {
          var $e = a[Oe];
          if (a.hasOwnProperty(Oe) && $e != null)
            switch (Oe) {
              case "checked":
                break;
              case "value":
                break;
              case "defaultValue":
                ue = $e;
              default:
                o.hasOwnProperty(Oe) || al(t, s, Oe, null, o, $e);
            }
        }
        for (var Te in o) {
          var Oe = o[Te];
          if ((($e = a[Te]), o.hasOwnProperty(Te) && (Oe != null || $e != null)))
            switch (Te) {
              case "type":
                f = Oe;
                break;
              case "name":
                m = Oe;
                break;
              case "checked":
                we = Oe;
                break;
              case "defaultChecked":
                Ve = Oe;
                break;
              case "value":
                R = Oe;
                break;
              case "defaultValue":
                V = Oe;
                break;
              case "children":
              case "dangerouslySetInnerHTML":
                if (Oe != null) throw Error(c(137, s));
                break;
              default:
                Oe !== $e && al(t, s, Te, Oe, o, $e);
            }
        }
        ps(t, R, V, ue, we, Ve, f, m);
        return;
      case "select":
        Oe = R = V = Te = null;
        for (f in a)
          if (((ue = a[f]), a.hasOwnProperty(f) && ue != null))
            switch (f) {
              case "value":
                break;
              case "multiple":
                Oe = ue;
              default:
                o.hasOwnProperty(f) || al(t, s, f, null, o, ue);
            }
        for (m in o)
          if (((f = o[m]), (ue = a[m]), o.hasOwnProperty(m) && (f != null || ue != null)))
            switch (m) {
              case "value":
                Te = f;
                break;
              case "defaultValue":
                V = f;
                break;
              case "multiple":
                R = f;
              default:
                f !== ue && al(t, s, m, f, o, ue);
            }
        (s = V),
          (a = R),
          (o = Oe),
          Te != null
            ? An(t, !!a, Te, !1)
            : !!o != !!a && (s != null ? An(t, !!a, s, !0) : An(t, !!a, a ? [] : "", !1));
        return;
      case "textarea":
        Oe = Te = null;
        for (V in a)
          if (((m = a[V]), a.hasOwnProperty(V) && m != null && !o.hasOwnProperty(V)))
            switch (V) {
              case "value":
                break;
              case "children":
                break;
              default:
                al(t, s, V, null, o, m);
            }
        for (R in o)
          if (((m = o[R]), (f = a[R]), o.hasOwnProperty(R) && (m != null || f != null)))
            switch (R) {
              case "value":
                Te = m;
                break;
              case "defaultValue":
                Oe = m;
                break;
              case "children":
                break;
              case "dangerouslySetInnerHTML":
                if (m != null) throw Error(c(91));
                break;
              default:
                m !== f && al(t, s, R, m, o, f);
            }
        tl(t, Te, Oe);
        return;
      case "option":
        for (var Zt in a)
          if (((Te = a[Zt]), a.hasOwnProperty(Zt) && Te != null && !o.hasOwnProperty(Zt)))
            switch (Zt) {
              case "selected":
                t.selected = !1;
                break;
              default:
                al(t, s, Zt, null, o, Te);
            }
        for (ue in o)
          if (
            ((Te = o[ue]),
            (Oe = a[ue]),
            o.hasOwnProperty(ue) && Te !== Oe && (Te != null || Oe != null))
          )
            switch (ue) {
              case "selected":
                t.selected = Te && typeof Te != "function" && typeof Te != "symbol";
                break;
              default:
                al(t, s, ue, Te, o, Oe);
            }
        return;
      case "img":
      case "link":
      case "area":
      case "base":
      case "br":
      case "col":
      case "embed":
      case "hr":
      case "keygen":
      case "meta":
      case "param":
      case "source":
      case "track":
      case "wbr":
      case "menuitem":
        for (var ss in a)
          (Te = a[ss]),
            a.hasOwnProperty(ss) &&
              Te != null &&
              !o.hasOwnProperty(ss) &&
              al(t, s, ss, null, o, Te);
        for (we in o)
          if (
            ((Te = o[we]),
            (Oe = a[we]),
            o.hasOwnProperty(we) && Te !== Oe && (Te != null || Oe != null))
          )
            switch (we) {
              case "children":
              case "dangerouslySetInnerHTML":
                if (Te != null) throw Error(c(137, s));
                break;
              default:
                al(t, s, we, Te, o, Oe);
            }
        return;
      default:
        if (Pt(s)) {
          for (var rl in a)
            (Te = a[rl]),
              a.hasOwnProperty(rl) &&
                Te !== void 0 &&
                !o.hasOwnProperty(rl) &&
                zj(t, s, rl, void 0, o, Te);
          for (Ve in o)
            (Te = o[Ve]),
              (Oe = a[Ve]),
              !o.hasOwnProperty(Ve) ||
                Te === Oe ||
                (Te === void 0 && Oe === void 0) ||
                zj(t, s, Ve, Te, o, Oe);
          return;
        }
    }
    for (var fe in a)
      (Te = a[fe]),
        a.hasOwnProperty(fe) && Te != null && !o.hasOwnProperty(fe) && al(t, s, fe, null, o, Te);
    for ($e in o)
      (Te = o[$e]),
        (Oe = a[$e]),
        !o.hasOwnProperty($e) || Te === Oe || (Te == null && Oe == null) || al(t, s, $e, Te, o, Oe);
  }
  function sf(t) {
    switch (t) {
      case "css":
      case "script":
      case "font":
      case "img":
      case "image":
      case "input":
      case "link":
        return !0;
      default:
        return !1;
    }
  }
  function aS() {
    if (typeof performance.getEntriesByType == "function") {
      for (
        var t = 0, s = 0, a = performance.getEntriesByType("resource"), o = 0;
        o < a.length;
        o++
      ) {
        var m = a[o],
          f = m.transferSize,
          R = m.initiatorType,
          V = m.duration;
        if (f && V && sf(R)) {
          for (R = 0, V = m.responseEnd, o += 1; o < a.length; o++) {
            var ue = a[o],
              we = ue.startTime;
            if (we > V) break;
            var Ve = ue.transferSize,
              $e = ue.initiatorType;
            Ve &&
              sf($e) &&
              ((ue = ue.responseEnd), (R += Ve * (ue < V ? 1 : (V - we) / (ue - we))));
          }
          if ((--o, (s += (8 * (f + R)) / (m.duration / 1e3)), t++, 10 < t)) break;
        }
      }
      if (0 < t) return s / t / 1e6;
    }
    return navigator.connection && ((t = navigator.connection.downlink), typeof t == "number")
      ? t
      : 5;
  }
  var Rj = null,
    Zj = null;
  function yh(t) {
    return t.nodeType === 9 ? t : t.ownerDocument;
  }
  function nf(t) {
    switch (t) {
      case "http://www.w3.org/2000/svg":
        return 1;
      case "http://www.w3.org/1998/Math/MathML":
        return 2;
      default:
        return 0;
    }
  }
  function lf(t, s) {
    if (t === 0)
      switch (s) {
        case "svg":
          return 1;
        case "math":
          return 2;
        default:
          return 0;
      }
    return t === 1 && s === "foreignObject" ? 0 : t;
  }
  function Ej(t, s) {
    return (
      t === "textarea" ||
      t === "noscript" ||
      typeof s.children == "string" ||
      typeof s.children == "number" ||
      typeof s.children == "bigint" ||
      (typeof s.dangerouslySetInnerHTML == "object" &&
        s.dangerouslySetInnerHTML !== null &&
        s.dangerouslySetInnerHTML.__html != null)
    );
  }
  var Pj = null;
  function rS() {
    var t = window.event;
    return t && t.type === "popstate" ? (t === Pj ? !1 : ((Pj = t), !0)) : ((Pj = null), !1);
  }
  var af = typeof setTimeout == "function" ? setTimeout : void 0,
    cS = typeof clearTimeout == "function" ? clearTimeout : void 0,
    rf = typeof Promise == "function" ? Promise : void 0,
    oS =
      typeof queueMicrotask == "function"
        ? queueMicrotask
        : typeof rf < "u"
          ? function (t) {
              return rf.resolve(null).then(t).catch(dS);
            }
          : af;
  function dS(t) {
    setTimeout(function () {
      throw t;
    });
  }
  function Dc(t) {
    return t === "head";
  }
  function cf(t, s) {
    var a = s,
      o = 0;
    do {
      var m = a.nextSibling;
      if ((t.removeChild(a), m && m.nodeType === 8))
        if (((a = m.data), a === "/$" || a === "/&")) {
          if (o === 0) {
            t.removeChild(m), nd(s);
            return;
          }
          o--;
        } else if (a === "$" || a === "$?" || a === "$~" || a === "$!" || a === "&") o++;
        else if (a === "html") su(t.ownerDocument.documentElement);
        else if (a === "head") {
          (a = t.ownerDocument.head), su(a);
          for (var f = a.firstChild; f; ) {
            var R = f.nextSibling,
              V = f.nodeName;
            f[Ls] ||
              V === "SCRIPT" ||
              V === "STYLE" ||
              (V === "LINK" && f.rel.toLowerCase() === "stylesheet") ||
              a.removeChild(f),
              (f = R);
          }
        } else a === "body" && su(t.ownerDocument.body);
      a = m;
    } while (a);
    nd(s);
  }
  function of(t, s) {
    var a = t;
    t = 0;
    do {
      var o = a.nextSibling;
      if (
        (a.nodeType === 1
          ? s
            ? ((a._stashedDisplay = a.style.display), (a.style.display = "none"))
            : ((a.style.display = a._stashedDisplay || ""),
              a.getAttribute("style") === "" && a.removeAttribute("style"))
          : a.nodeType === 3 &&
            (s
              ? ((a._stashedText = a.nodeValue), (a.nodeValue = ""))
              : (a.nodeValue = a._stashedText || "")),
        o && o.nodeType === 8)
      )
        if (((a = o.data), a === "/$")) {
          if (t === 0) break;
          t--;
        } else (a !== "$" && a !== "$?" && a !== "$~" && a !== "$!") || t++;
      a = o;
    } while (a);
  }
  function Bj(t) {
    var s = t.firstChild;
    for (s && s.nodeType === 10 && (s = s.nextSibling); s; ) {
      var a = s;
      switch (((s = s.nextSibling), a.nodeName)) {
        case "HTML":
        case "HEAD":
        case "BODY":
          Bj(a), jn(a);
          continue;
        case "SCRIPT":
        case "STYLE":
          continue;
        case "LINK":
          if (a.rel.toLowerCase() === "stylesheet") continue;
      }
      t.removeChild(a);
    }
  }
  function uS(t, s, a, o) {
    for (; t.nodeType === 1; ) {
      var m = a;
      if (t.nodeName.toLowerCase() !== s.toLowerCase()) {
        if (!o && (t.nodeName !== "INPUT" || t.type !== "hidden")) break;
      } else if (o) {
        if (!t[Ls])
          switch (s) {
            case "meta":
              if (!t.hasAttribute("itemprop")) break;
              return t;
            case "link":
              if (
                ((f = t.getAttribute("rel")),
                f === "stylesheet" && t.hasAttribute("data-precedence"))
              )
                break;
              if (
                f !== m.rel ||
                t.getAttribute("href") !== (m.href == null || m.href === "" ? null : m.href) ||
                t.getAttribute("crossorigin") !== (m.crossOrigin == null ? null : m.crossOrigin) ||
                t.getAttribute("title") !== (m.title == null ? null : m.title)
              )
                break;
              return t;
            case "style":
              if (t.hasAttribute("data-precedence")) break;
              return t;
            case "script":
              if (
                ((f = t.getAttribute("src")),
                (f !== (m.src == null ? null : m.src) ||
                  t.getAttribute("type") !== (m.type == null ? null : m.type) ||
                  t.getAttribute("crossorigin") !==
                    (m.crossOrigin == null ? null : m.crossOrigin)) &&
                  f &&
                  t.hasAttribute("async") &&
                  !t.hasAttribute("itemprop"))
              )
                break;
              return t;
            default:
              return t;
          }
      } else if (s === "input" && t.type === "hidden") {
        var f = m.name == null ? null : "" + m.name;
        if (m.type === "hidden" && t.getAttribute("name") === f) return t;
      } else return t;
      if (((t = Ga(t.nextSibling)), t === null)) break;
    }
    return null;
  }
  function hS(t, s, a) {
    if (s === "") return null;
    for (; t.nodeType !== 3; )
      if (
        ((t.nodeType !== 1 || t.nodeName !== "INPUT" || t.type !== "hidden") && !a) ||
        ((t = Ga(t.nextSibling)), t === null)
      )
        return null;
    return t;
  }
  function df(t, s) {
    for (; t.nodeType !== 8; )
      if (
        ((t.nodeType !== 1 || t.nodeName !== "INPUT" || t.type !== "hidden") && !s) ||
        ((t = Ga(t.nextSibling)), t === null)
      )
        return null;
    return t;
  }
  function Oj(t) {
    return t.data === "$?" || t.data === "$~";
  }
  function Lj(t) {
    return t.data === "$!" || (t.data === "$?" && t.ownerDocument.readyState !== "loading");
  }
  function xS(t, s) {
    var a = t.ownerDocument;
    if (t.data === "$~") t._reactRetry = s;
    else if (t.data !== "$?" || a.readyState !== "loading") s();
    else {
      var o = function () {
        s(), a.removeEventListener("DOMContentLoaded", o);
      };
      a.addEventListener("DOMContentLoaded", o), (t._reactRetry = o);
    }
  }
  function Ga(t) {
    for (; t != null; t = t.nextSibling) {
      var s = t.nodeType;
      if (s === 1 || s === 3) break;
      if (s === 8) {
        if (
          ((s = t.data),
          s === "$" ||
            s === "$!" ||
            s === "$?" ||
            s === "$~" ||
            s === "&" ||
            s === "F!" ||
            s === "F")
        )
          break;
        if (s === "/$" || s === "/&") return null;
      }
    }
    return t;
  }
  var Hj = null;
  function uf(t) {
    t = t.nextSibling;
    for (var s = 0; t; ) {
      if (t.nodeType === 8) {
        var a = t.data;
        if (a === "/$" || a === "/&") {
          if (s === 0) return Ga(t.nextSibling);
          s--;
        } else (a !== "$" && a !== "$!" && a !== "$?" && a !== "$~" && a !== "&") || s++;
      }
      t = t.nextSibling;
    }
    return null;
  }
  function hf(t) {
    t = t.previousSibling;
    for (var s = 0; t; ) {
      if (t.nodeType === 8) {
        var a = t.data;
        if (a === "$" || a === "$!" || a === "$?" || a === "$~" || a === "&") {
          if (s === 0) return t;
          s--;
        } else (a !== "/$" && a !== "/&") || s++;
      }
      t = t.previousSibling;
    }
    return null;
  }
  function xf(t, s, a) {
    switch (((s = yh(a)), t)) {
      case "html":
        if (((t = s.documentElement), !t)) throw Error(c(452));
        return t;
      case "head":
        if (((t = s.head), !t)) throw Error(c(453));
        return t;
      case "body":
        if (((t = s.body), !t)) throw Error(c(454));
        return t;
      default:
        throw Error(c(451));
    }
  }
  function su(t) {
    for (var s = t.attributes; s.length; ) t.removeAttributeNode(s[0]);
    jn(t);
  }
  var Ya = new Map(),
    jf = new Set();
  function vh(t) {
    return typeof t.getRootNode == "function"
      ? t.getRootNode()
      : t.nodeType === 9
        ? t
        : t.ownerDocument;
  }
  var nc = Y.d;
  Y.d = { f: jS, r: pS, D: mS, C: bS, L: gS, m: fS, X: vS, S: yS, M: IS };
  function jS() {
    var t = nc.f(),
      s = hh();
    return t || s;
  }
  function pS(t) {
    var s = Ue(t);
    s !== null && s.tag === 5 && s.type === "form" ? Db(s) : nc.r(t);
  }
  var ed = typeof document > "u" ? null : document;
  function pf(t, s, a) {
    var o = ed;
    if (o && typeof s == "string" && s) {
      var m = Hs(s);
      (m = 'link[rel="' + t + '"][href="' + m + '"]'),
        typeof a == "string" && (m += '[crossorigin="' + a + '"]'),
        jf.has(m) ||
          (jf.add(m),
          (t = { rel: t, crossOrigin: a, href: s }),
          o.querySelector(m) === null &&
            ((s = o.createElement("link")), Zi(s, "link", t), Ot(s), o.head.appendChild(s)));
    }
  }
  function mS(t) {
    nc.D(t), pf("dns-prefetch", t, null);
  }
  function bS(t, s) {
    nc.C(t, s), pf("preconnect", t, s);
  }
  function gS(t, s, a) {
    nc.L(t, s, a);
    var o = ed;
    if (o && t && s) {
      var m = 'link[rel="preload"][as="' + Hs(s) + '"]';
      s === "image" && a && a.imageSrcSet
        ? ((m += '[imagesrcset="' + Hs(a.imageSrcSet) + '"]'),
          typeof a.imageSizes == "string" && (m += '[imagesizes="' + Hs(a.imageSizes) + '"]'))
        : (m += '[href="' + Hs(t) + '"]');
      var f = m;
      switch (s) {
        case "style":
          f = td(t);
          break;
        case "script":
          f = sd(t);
      }
      Ya.has(f) ||
        ((t = g(
          { rel: "preload", href: s === "image" && a && a.imageSrcSet ? void 0 : t, as: s },
          a,
        )),
        Ya.set(f, t),
        o.querySelector(m) !== null ||
          (s === "style" && o.querySelector(nu(f))) ||
          (s === "script" && o.querySelector(lu(f))) ||
          ((s = o.createElement("link")), Zi(s, "link", t), Ot(s), o.head.appendChild(s)));
    }
  }
  function fS(t, s) {
    nc.m(t, s);
    var a = ed;
    if (a && t) {
      var o = s && typeof s.as == "string" ? s.as : "script",
        m = 'link[rel="modulepreload"][as="' + Hs(o) + '"][href="' + Hs(t) + '"]',
        f = m;
      switch (o) {
        case "audioworklet":
        case "paintworklet":
        case "serviceworker":
        case "sharedworker":
        case "worker":
        case "script":
          f = sd(t);
      }
      if (
        !Ya.has(f) &&
        ((t = g({ rel: "modulepreload", href: t }, s)), Ya.set(f, t), a.querySelector(m) === null)
      ) {
        switch (o) {
          case "audioworklet":
          case "paintworklet":
          case "serviceworker":
          case "sharedworker":
          case "worker":
          case "script":
            if (a.querySelector(lu(f))) return;
        }
        (o = a.createElement("link")), Zi(o, "link", t), Ot(o), a.head.appendChild(o);
      }
    }
  }
  function yS(t, s, a) {
    nc.S(t, s, a);
    var o = ed;
    if (o && t) {
      var m = Gt(o).hoistableStyles,
        f = td(t);
      s = s || "default";
      var R = m.get(f);
      if (!R) {
        var V = { loading: 0, preload: null };
        if ((R = o.querySelector(nu(f)))) V.loading = 5;
        else {
          (t = g({ rel: "stylesheet", href: t, "data-precedence": s }, a)),
            (a = Ya.get(f)) && Gj(t, a);
          var ue = (R = o.createElement("link"));
          Ot(ue),
            Zi(ue, "link", t),
            (ue._p = new Promise(function (we, Ve) {
              (ue.onload = we), (ue.onerror = Ve);
            })),
            ue.addEventListener("load", function () {
              V.loading |= 1;
            }),
            ue.addEventListener("error", function () {
              V.loading |= 2;
            }),
            (V.loading |= 4),
            Ih(R, s, o);
        }
        (R = { type: "stylesheet", instance: R, count: 1, state: V }), m.set(f, R);
      }
    }
  }
  function vS(t, s) {
    nc.X(t, s);
    var a = ed;
    if (a && t) {
      var o = Gt(a).hoistableScripts,
        m = sd(t),
        f = o.get(m);
      f ||
        ((f = a.querySelector(lu(m))),
        f ||
          ((t = g({ src: t, async: !0 }, s)),
          (s = Ya.get(m)) && Yj(t, s),
          (f = a.createElement("script")),
          Ot(f),
          Zi(f, "link", t),
          a.head.appendChild(f)),
        (f = { type: "script", instance: f, count: 1, state: null }),
        o.set(m, f));
    }
  }
  function IS(t, s) {
    nc.M(t, s);
    var a = ed;
    if (a && t) {
      var o = Gt(a).hoistableScripts,
        m = sd(t),
        f = o.get(m);
      f ||
        ((f = a.querySelector(lu(m))),
        f ||
          ((t = g({ src: t, async: !0, type: "module" }, s)),
          (s = Ya.get(m)) && Yj(t, s),
          (f = a.createElement("script")),
          Ot(f),
          Zi(f, "link", t),
          a.head.appendChild(f)),
        (f = { type: "script", instance: f, count: 1, state: null }),
        o.set(m, f));
    }
  }
  function mf(t, s, a, o) {
    var m = (m = re.current) ? vh(m) : null;
    if (!m) throw Error(c(446));
    switch (t) {
      case "meta":
      case "title":
        return null;
      case "style":
        return typeof a.precedence == "string" && typeof a.href == "string"
          ? ((s = td(a.href)),
            (a = Gt(m).hoistableStyles),
            (o = a.get(s)),
            o || ((o = { type: "style", instance: null, count: 0, state: null }), a.set(s, o)),
            o)
          : { type: "void", instance: null, count: 0, state: null };
      case "link":
        if (
          a.rel === "stylesheet" &&
          typeof a.href == "string" &&
          typeof a.precedence == "string"
        ) {
          t = td(a.href);
          var f = Gt(m).hoistableStyles,
            R = f.get(t);
          if (
            (R ||
              ((m = m.ownerDocument || m),
              (R = {
                type: "stylesheet",
                instance: null,
                count: 0,
                state: { loading: 0, preload: null },
              }),
              f.set(t, R),
              (f = m.querySelector(nu(t))) && !f._p && ((R.instance = f), (R.state.loading = 5)),
              Ya.has(t) ||
                ((a = {
                  rel: "preload",
                  as: "style",
                  href: a.href,
                  crossOrigin: a.crossOrigin,
                  integrity: a.integrity,
                  media: a.media,
                  hrefLang: a.hrefLang,
                  referrerPolicy: a.referrerPolicy,
                }),
                Ya.set(t, a),
                f || CS(m, t, a, R.state))),
            s && o === null)
          )
            throw Error(c(528, ""));
          return R;
        }
        if (s && o !== null) throw Error(c(529, ""));
        return null;
      case "script":
        return (
          (s = a.async),
          (a = a.src),
          typeof a == "string" && s && typeof s != "function" && typeof s != "symbol"
            ? ((s = sd(a)),
              (a = Gt(m).hoistableScripts),
              (o = a.get(s)),
              o || ((o = { type: "script", instance: null, count: 0, state: null }), a.set(s, o)),
              o)
            : { type: "void", instance: null, count: 0, state: null }
        );
      default:
        throw Error(c(444, t));
    }
  }
  function td(t) {
    return 'href="' + Hs(t) + '"';
  }
  function nu(t) {
    return 'link[rel="stylesheet"][' + t + "]";
  }
  function bf(t) {
    return g({}, t, { "data-precedence": t.precedence, precedence: null });
  }
  function CS(t, s, a, o) {
    t.querySelector('link[rel="preload"][as="style"][' + s + "]")
      ? (o.loading = 1)
      : ((s = t.createElement("link")),
        (o.preload = s),
        s.addEventListener("load", function () {
          return (o.loading |= 1);
        }),
        s.addEventListener("error", function () {
          return (o.loading |= 2);
        }),
        Zi(s, "link", a),
        Ot(s),
        t.head.appendChild(s));
  }
  function sd(t) {
    return '[src="' + Hs(t) + '"]';
  }
  function lu(t) {
    return "script[async]" + t;
  }
  function gf(t, s, a) {
    if ((s.count++, s.instance === null))
      switch (s.type) {
        case "style":
          var o = t.querySelector('style[data-href~="' + Hs(a.href) + '"]');
          if (o) return ((s.instance = o), Ot(o), o);
          var m = g({}, a, {
            "data-href": a.href,
            "data-precedence": a.precedence,
            href: null,
            precedence: null,
          });
          return (
            (o = (t.ownerDocument || t).createElement("style")),
            Ot(o),
            Zi(o, "style", m),
            Ih(o, a.precedence, t),
            (s.instance = o)
          );
        case "stylesheet":
          m = td(a.href);
          var f = t.querySelector(nu(m));
          if (f) return ((s.state.loading |= 4), (s.instance = f), Ot(f), f);
          (o = bf(a)),
            (m = Ya.get(m)) && Gj(o, m),
            (f = (t.ownerDocument || t).createElement("link")),
            Ot(f);
          var R = f;
          return (
            (R._p = new Promise(function (V, ue) {
              (R.onload = V), (R.onerror = ue);
            })),
            Zi(f, "link", o),
            (s.state.loading |= 4),
            Ih(f, a.precedence, t),
            (s.instance = f)
          );
        case "script":
          return (
            (f = sd(a.src)),
            (m = t.querySelector(lu(f)))
              ? ((s.instance = m), Ot(m), m)
              : ((o = a),
                (m = Ya.get(f)) && ((o = g({}, a)), Yj(o, m)),
                (t = t.ownerDocument || t),
                (m = t.createElement("script")),
                Ot(m),
                Zi(m, "link", o),
                t.head.appendChild(m),
                (s.instance = m))
          );
        case "void":
          return null;
        default:
          throw Error(c(443, s.type));
      }
    else
      s.type === "stylesheet" &&
        (s.state.loading & 4) === 0 &&
        ((o = s.instance), (s.state.loading |= 4), Ih(o, a.precedence, t));
    return s.instance;
  }
  function Ih(t, s, a) {
    for (
      var o = a.querySelectorAll('link[rel="stylesheet"][data-precedence],style[data-precedence]'),
        m = o.length ? o[o.length - 1] : null,
        f = m,
        R = 0;
      R < o.length;
      R++
    ) {
      var V = o[R];
      if (V.dataset.precedence === s) f = V;
      else if (f !== m) break;
    }
    f
      ? f.parentNode.insertBefore(t, f.nextSibling)
      : ((s = a.nodeType === 9 ? a.head : a), s.insertBefore(t, s.firstChild));
  }
  function Gj(t, s) {
    t.crossOrigin == null && (t.crossOrigin = s.crossOrigin),
      t.referrerPolicy == null && (t.referrerPolicy = s.referrerPolicy),
      t.title == null && (t.title = s.title);
  }
  function Yj(t, s) {
    t.crossOrigin == null && (t.crossOrigin = s.crossOrigin),
      t.referrerPolicy == null && (t.referrerPolicy = s.referrerPolicy),
      t.integrity == null && (t.integrity = s.integrity);
  }
  var Ch = null;
  function ff(t, s, a) {
    if (Ch === null) {
      var o = new Map(),
        m = (Ch = new Map());
      m.set(a, o);
    } else (m = Ch), (o = m.get(a)), o || ((o = new Map()), m.set(a, o));
    if (o.has(t)) return o;
    for (o.set(t, null), a = a.getElementsByTagName(t), m = 0; m < a.length; m++) {
      var f = a[m];
      if (
        !(f[Ls] || f[_t] || (t === "link" && f.getAttribute("rel") === "stylesheet")) &&
        f.namespaceURI !== "http://www.w3.org/2000/svg"
      ) {
        var R = f.getAttribute(s) || "";
        R = t + R;
        var V = o.get(R);
        V ? V.push(f) : o.set(R, [f]);
      }
    }
    return o;
  }
  function yf(t, s, a) {
    (t = t.ownerDocument || t),
      t.head.insertBefore(a, s === "title" ? t.querySelector("head > title") : null);
  }
  function SS(t, s, a) {
    if (a === 1 || s.itemProp != null) return !1;
    switch (t) {
      case "meta":
      case "title":
        return !0;
      case "style":
        if (typeof s.precedence != "string" || typeof s.href != "string" || s.href === "") break;
        return !0;
      case "link":
        if (
          typeof s.rel != "string" ||
          typeof s.href != "string" ||
          s.href === "" ||
          s.onLoad ||
          s.onError
        )
          break;
        switch (s.rel) {
          case "stylesheet":
            return ((t = s.disabled), typeof s.precedence == "string" && t == null);
          default:
            return !0;
        }
      case "script":
        if (
          s.async &&
          typeof s.async != "function" &&
          typeof s.async != "symbol" &&
          !s.onLoad &&
          !s.onError &&
          s.src &&
          typeof s.src == "string"
        )
          return !0;
    }
    return !1;
  }
  function vf(t) {
    return !(t.type === "stylesheet" && (t.state.loading & 3) === 0);
  }
  function kS(t, s, a, o) {
    if (
      a.type === "stylesheet" &&
      (typeof o.media != "string" || matchMedia(o.media).matches !== !1) &&
      (a.state.loading & 4) === 0
    ) {
      if (a.instance === null) {
        var m = td(o.href),
          f = s.querySelector(nu(m));
        if (f) {
          (s = f._p),
            s !== null &&
              typeof s == "object" &&
              typeof s.then == "function" &&
              (t.count++, (t = Sh.bind(t)), s.then(t, t)),
            (a.state.loading |= 4),
            (a.instance = f),
            Ot(f);
          return;
        }
        (f = s.ownerDocument || s),
          (o = bf(o)),
          (m = Ya.get(m)) && Gj(o, m),
          (f = f.createElement("link")),
          Ot(f);
        var R = f;
        (R._p = new Promise(function (V, ue) {
          (R.onload = V), (R.onerror = ue);
        })),
          Zi(f, "link", o),
          (a.instance = f);
      }
      t.stylesheets === null && (t.stylesheets = new Map()),
        t.stylesheets.set(a, s),
        (s = a.state.preload) &&
          (a.state.loading & 3) === 0 &&
          (t.count++,
          (a = Sh.bind(t)),
          s.addEventListener("load", a),
          s.addEventListener("error", a));
    }
  }
  var Wj = 0;
  function NS(t, s) {
    return (
      t.stylesheets && t.count === 0 && Nh(t, t.stylesheets),
      0 < t.count || 0 < t.imgCount
        ? function (a) {
            var o = setTimeout(function () {
              if ((t.stylesheets && Nh(t, t.stylesheets), t.unsuspend)) {
                var f = t.unsuspend;
                (t.unsuspend = null), f();
              }
            }, 6e4 + s);
            0 < t.imgBytes && Wj === 0 && (Wj = 62500 * aS());
            var m = setTimeout(
              function () {
                if (
                  ((t.waitingForImages = !1),
                  t.count === 0 && (t.stylesheets && Nh(t, t.stylesheets), t.unsuspend))
                ) {
                  var f = t.unsuspend;
                  (t.unsuspend = null), f();
                }
              },
              (t.imgBytes > Wj ? 50 : 800) + s,
            );
            return (
              (t.unsuspend = a),
              function () {
                (t.unsuspend = null), clearTimeout(o), clearTimeout(m);
              }
            );
          }
        : null
    );
  }
  function Sh() {
    if ((this.count--, this.count === 0 && (this.imgCount === 0 || !this.waitingForImages))) {
      if (this.stylesheets) Nh(this, this.stylesheets);
      else if (this.unsuspend) {
        var t = this.unsuspend;
        (this.unsuspend = null), t();
      }
    }
  }
  var kh = null;
  function Nh(t, s) {
    (t.stylesheets = null),
      t.unsuspend !== null &&
        (t.count++, (kh = new Map()), s.forEach(wS, t), (kh = null), Sh.call(t));
  }
  function wS(t, s) {
    if (!(s.state.loading & 4)) {
      var a = kh.get(t);
      if (a) var o = a.get(null);
      else {
        (a = new Map()), kh.set(t, a);
        for (
          var m = t.querySelectorAll("link[data-precedence],style[data-precedence]"), f = 0;
          f < m.length;
          f++
        ) {
          var R = m[f];
          (R.nodeName === "LINK" || R.getAttribute("media") !== "not all") &&
            (a.set(R.dataset.precedence, R), (o = R));
        }
        o && a.set(null, o);
      }
      (m = s.instance),
        (R = m.getAttribute("data-precedence")),
        (f = a.get(R) || o),
        f === o && a.set(null, m),
        a.set(R, m),
        this.count++,
        (o = Sh.bind(this)),
        m.addEventListener("load", o),
        m.addEventListener("error", o),
        f
          ? f.parentNode.insertBefore(m, f.nextSibling)
          : ((t = t.nodeType === 9 ? t.head : t), t.insertBefore(m, t.firstChild)),
        (s.state.loading |= 4);
    }
  }
  var iu = {
    $$typeof: T,
    Provider: null,
    Consumer: null,
    _currentValue: Q,
    _currentValue2: Q,
    _threadCount: 0,
  };
  function MS(t, s, a, o, m, f, R, V, ue) {
    (this.tag = 1),
      (this.containerInfo = t),
      (this.pingCache = this.current = this.pendingChildren = null),
      (this.timeoutHandle = -1),
      (this.callbackNode =
        this.next =
        this.pendingContext =
        this.context =
        this.cancelPendingCommit =
          null),
      (this.callbackPriority = 0),
      (this.expirationTimes = ct(-1)),
      (this.entangledLanes =
        this.shellSuspendCounter =
        this.errorRecoveryDisabledLanes =
        this.expiredLanes =
        this.warmLanes =
        this.pingedLanes =
        this.suspendedLanes =
        this.pendingLanes =
          0),
      (this.entanglements = ct(0)),
      (this.hiddenUpdates = ct(null)),
      (this.identifierPrefix = o),
      (this.onUncaughtError = m),
      (this.onCaughtError = f),
      (this.onRecoverableError = R),
      (this.pooledCache = null),
      (this.pooledCacheLanes = 0),
      (this.formState = ue),
      (this.incompleteTransitions = new Map());
  }
  function If(t, s, a, o, m, f, R, V, ue, we, Ve, $e) {
    return (
      (t = new MS(t, s, a, R, ue, we, Ve, $e, V)),
      (s = 1),
      f === !0 && (s |= 24),
      (f = ms(3, null, null, s)),
      (t.current = f),
      (f.stateNode = t),
      (s = Ix()),
      s.refCount++,
      (t.pooledCache = s),
      s.refCount++,
      (f.memoizedState = { element: o, isDehydrated: a, cache: s }),
      Nx(f),
      t
    );
  }
  function Cf(t) {
    return t ? ((t = xc), t) : xc;
  }
  function Sf(t, s, a, o, m, f) {
    (m = Cf(m)),
      o.context === null ? (o.context = m) : (o.pendingContext = m),
      (o = fc(s)),
      (o.payload = { element: a }),
      (f = f === void 0 ? null : f),
      f !== null && (o.callback = f),
      (a = yc(t, o, s)),
      a !== null && (ba(a, t, s), Bd(a, t, s));
  }
  function kf(t, s) {
    if (((t = t.memoizedState), t !== null && t.dehydrated !== null)) {
      var a = t.retryLane;
      t.retryLane = a !== 0 && a < s ? a : s;
    }
  }
  function Fj(t, s) {
    kf(t, s), (t = t.alternate) && kf(t, s);
  }
  function Nf(t) {
    if (t.tag === 13 || t.tag === 31) {
      var s = mr(t, 67108864);
      s !== null && ba(s, t, 67108864), Fj(t, 67108864);
    }
  }
  function wf(t) {
    if (t.tag === 13 || t.tag === 31) {
      var s = Za();
      s = ts(s);
      var a = mr(t, s);
      a !== null && ba(a, t, s), Fj(t, s);
    }
  }
  var wh = !0;
  function AS(t, s, a, o) {
    var m = B.T;
    B.T = null;
    var f = Y.p;
    try {
      (Y.p = 2), Uj(t, s, a, o);
    } finally {
      (Y.p = f), (B.T = m);
    }
  }
  function DS(t, s, a, o) {
    var m = B.T;
    B.T = null;
    var f = Y.p;
    try {
      (Y.p = 8), Uj(t, s, a, o);
    } finally {
      (Y.p = f), (B.T = m);
    }
  }
  function Uj(t, s, a, o) {
    if (wh) {
      var m = Qj(o);
      if (m === null) Tj(t, s, o, Mh, a), Af(t, o);
      else if (zS(m, t, s, a, o)) o.stopPropagation();
      else if ((Af(t, o), s & 4 && -1 < TS.indexOf(t))) {
        for (; m !== null; ) {
          var f = Ue(m);
          if (f !== null)
            switch (f.tag) {
              case 3:
                if (((f = f.stateNode), f.current.memoizedState.isDehydrated)) {
                  var R = be(f.pendingLanes);
                  if (R !== 0) {
                    var V = f;
                    for (V.pendingLanes |= 2, V.entangledLanes |= 2; R; ) {
                      var ue = 1 << (31 - pt(R));
                      (V.entanglements[1] |= ue), (R &= ~ue);
                    }
                    Sr(f), (Wn & 6) === 0 && ((dh = ft() + 500), _d(0));
                  }
                }
                break;
              case 31:
              case 13:
                (V = mr(f, 2)), V !== null && ba(V, f, 2), hh(), Fj(f, 2);
            }
          if (((f = Qj(o)), f === null && Tj(t, s, o, Mh, a), f === m)) break;
          m = f;
        }
        m !== null && o.stopPropagation();
      } else Tj(t, s, o, null, a);
    }
  }
  function Qj(t) {
    return ((t = Dn(t)), Vj(t));
  }
  var Mh = null;
  function Vj(t) {
    if (((Mh = null), (t = Qt(t)), t !== null)) {
      var s = d(t);
      if (s === null) t = null;
      else {
        var a = s.tag;
        if (a === 13) {
          if (((t = h(s)), t !== null)) return t;
          t = null;
        } else if (a === 31) {
          if (((t = x(s)), t !== null)) return t;
          t = null;
        } else if (a === 3) {
          if (s.stateNode.current.memoizedState.isDehydrated)
            return s.tag === 3 ? s.stateNode.containerInfo : null;
          t = null;
        } else s !== t && (t = null);
      }
    }
    return ((Mh = t), null);
  }
  function Mf(t) {
    switch (t) {
      case "beforetoggle":
      case "cancel":
      case "click":
      case "close":
      case "contextmenu":
      case "copy":
      case "cut":
      case "auxclick":
      case "dblclick":
      case "dragend":
      case "dragstart":
      case "drop":
      case "focusin":
      case "focusout":
      case "input":
      case "invalid":
      case "keydown":
      case "keypress":
      case "keyup":
      case "mousedown":
      case "mouseup":
      case "paste":
      case "pause":
      case "play":
      case "pointercancel":
      case "pointerdown":
      case "pointerup":
      case "ratechange":
      case "reset":
      case "resize":
      case "seeked":
      case "submit":
      case "toggle":
      case "touchcancel":
      case "touchend":
      case "touchstart":
      case "volumechange":
      case "change":
      case "selectionchange":
      case "textInput":
      case "compositionstart":
      case "compositionend":
      case "compositionupdate":
      case "beforeblur":
      case "afterblur":
      case "beforeinput":
      case "blur":
      case "fullscreenchange":
      case "focus":
      case "hashchange":
      case "popstate":
      case "select":
      case "selectstart":
        return 2;
      case "drag":
      case "dragenter":
      case "dragexit":
      case "dragleave":
      case "dragover":
      case "mousemove":
      case "mouseout":
      case "mouseover":
      case "pointermove":
      case "pointerout":
      case "pointerover":
      case "scroll":
      case "touchmove":
      case "wheel":
      case "mouseenter":
      case "mouseleave":
      case "pointerenter":
      case "pointerleave":
        return 8;
      case "message":
        switch (At()) {
          case Dt:
            return 2;
          case Mt:
            return 8;
          case ze:
          case st:
            return 32;
          case gt:
            return 268435456;
          default:
            return 32;
        }
      default:
        return 32;
    }
  }
  var Kj = !1,
    Tc = null,
    zc = null,
    Rc = null,
    au = new Map(),
    ru = new Map(),
    Zc = [],
    TS =
      "mousedown mouseup touchcancel touchend touchstart auxclick dblclick pointercancel pointerdown pointerup dragend dragstart drop compositionend compositionstart keydown keypress keyup input textInput copy cut paste click change contextmenu reset".split(
        " ",
      );
  function Af(t, s) {
    switch (t) {
      case "focusin":
      case "focusout":
        Tc = null;
        break;
      case "dragenter":
      case "dragleave":
        zc = null;
        break;
      case "mouseover":
      case "mouseout":
        Rc = null;
        break;
      case "pointerover":
      case "pointerout":
        au.delete(s.pointerId);
        break;
      case "gotpointercapture":
      case "lostpointercapture":
        ru.delete(s.pointerId);
    }
  }
  function cu(t, s, a, o, m, f) {
    return t === null || t.nativeEvent !== f
      ? ((t = {
          blockedOn: s,
          domEventName: a,
          eventSystemFlags: o,
          nativeEvent: f,
          targetContainers: [m],
        }),
        s !== null && ((s = Ue(s)), s !== null && Nf(s)),
        t)
      : ((t.eventSystemFlags |= o),
        (s = t.targetContainers),
        m !== null && s.indexOf(m) === -1 && s.push(m),
        t);
  }
  function zS(t, s, a, o, m) {
    switch (s) {
      case "focusin":
        return ((Tc = cu(Tc, t, s, a, o, m)), !0);
      case "dragenter":
        return ((zc = cu(zc, t, s, a, o, m)), !0);
      case "mouseover":
        return ((Rc = cu(Rc, t, s, a, o, m)), !0);
      case "pointerover":
        var f = m.pointerId;
        return (au.set(f, cu(au.get(f) || null, t, s, a, o, m)), !0);
      case "gotpointercapture":
        return ((f = m.pointerId), ru.set(f, cu(ru.get(f) || null, t, s, a, o, m)), !0);
    }
    return !1;
  }
  function Df(t) {
    var s = Qt(t.target);
    if (s !== null) {
      var a = d(s);
      if (a !== null) {
        if (((s = a.tag), s === 13)) {
          if (((s = h(a)), s !== null)) {
            (t.blockedOn = s),
              Ys(t.priority, function () {
                wf(a);
              });
            return;
          }
        } else if (s === 31) {
          if (((s = x(a)), s !== null)) {
            (t.blockedOn = s),
              Ys(t.priority, function () {
                wf(a);
              });
            return;
          }
        } else if (s === 3 && a.stateNode.current.memoizedState.isDehydrated) {
          t.blockedOn = a.tag === 3 ? a.stateNode.containerInfo : null;
          return;
        }
      }
    }
    t.blockedOn = null;
  }
  function Ah(t) {
    if (t.blockedOn !== null) return !1;
    for (var s = t.targetContainers; 0 < s.length; ) {
      var a = Qj(t.nativeEvent);
      if (a === null) {
        a = t.nativeEvent;
        var o = new a.constructor(a.type, a);
        (Ln = o), a.target.dispatchEvent(o), (Ln = null);
      } else return ((s = Ue(a)), s !== null && Nf(s), (t.blockedOn = a), !1);
      s.shift();
    }
    return !0;
  }
  function Tf(t, s, a) {
    Ah(t) && a.delete(s);
  }
  function RS() {
    (Kj = !1),
      Tc !== null && Ah(Tc) && (Tc = null),
      zc !== null && Ah(zc) && (zc = null),
      Rc !== null && Ah(Rc) && (Rc = null),
      au.forEach(Tf),
      ru.forEach(Tf);
  }
  function Dh(t, s) {
    t.blockedOn === s &&
      ((t.blockedOn = null),
      Kj || ((Kj = !0), l.unstable_scheduleCallback(l.unstable_NormalPriority, RS)));
  }
  var Th = null;
  function zf(t) {
    Th !== t &&
      ((Th = t),
      l.unstable_scheduleCallback(l.unstable_NormalPriority, function () {
        Th === t && (Th = null);
        for (var s = 0; s < t.length; s += 3) {
          var a = t[s],
            o = t[s + 1],
            m = t[s + 2];
          if (typeof o != "function") {
            if (Vj(o || a) === null) continue;
            break;
          }
          var f = Ue(a);
          f !== null &&
            (t.splice(s, 3),
            (s -= 3),
            Qx(f, { pending: !0, data: m, method: a.method, action: o }, o, m));
        }
      }));
  }
  function nd(t) {
    function s(ue) {
      return Dh(ue, t);
    }
    Tc !== null && Dh(Tc, t),
      zc !== null && Dh(zc, t),
      Rc !== null && Dh(Rc, t),
      au.forEach(s),
      ru.forEach(s);
    for (var a = 0; a < Zc.length; a++) {
      var o = Zc[a];
      o.blockedOn === t && (o.blockedOn = null);
    }
    for (; 0 < Zc.length && ((a = Zc[0]), a.blockedOn === null); )
      Df(a), a.blockedOn === null && Zc.shift();
    if (((a = (t.ownerDocument || t).$$reactFormReplay), a != null))
      for (o = 0; o < a.length; o += 3) {
        var m = a[o],
          f = a[o + 1],
          R = m[es] || null;
        if (typeof f == "function") R || zf(a);
        else if (R) {
          var V = null;
          if (f && f.hasAttribute("formAction")) {
            if (((m = f), (R = f[es] || null))) V = R.formAction;
            else if (Vj(m) !== null) continue;
          } else V = R.action;
          typeof V == "function" ? (a[o + 1] = V) : (a.splice(o, 3), (o -= 3)), zf(a);
        }
      }
  }
  function Rf() {
    function t(f) {
      f.canIntercept &&
        f.info === "react-transition" &&
        f.intercept({
          handler: function () {
            return new Promise(function (R) {
              return (m = R);
            });
          },
          focusReset: "manual",
          scroll: "manual",
        });
    }
    function s() {
      m !== null && (m(), (m = null)), o || setTimeout(a, 20);
    }
    function a() {
      if (!o && !navigation.transition) {
        var f = navigation.currentEntry;
        f &&
          f.url != null &&
          navigation.navigate(f.url, {
            state: f.getState(),
            info: "react-transition",
            history: "replace",
          });
      }
    }
    if (typeof navigation == "object") {
      var o = !1,
        m = null;
      return (
        navigation.addEventListener("navigate", t),
        navigation.addEventListener("navigatesuccess", s),
        navigation.addEventListener("navigateerror", s),
        setTimeout(a, 100),
        function () {
          (o = !0),
            navigation.removeEventListener("navigate", t),
            navigation.removeEventListener("navigatesuccess", s),
            navigation.removeEventListener("navigateerror", s),
            m !== null && (m(), (m = null));
        }
      );
    }
  }
  function Jj(t) {
    this._internalRoot = t;
  }
  (zh.prototype.render = Jj.prototype.render =
    function (t) {
      var s = this._internalRoot;
      if (s === null) throw Error(c(409));
      var a = s.current,
        o = Za();
      Sf(a, o, t, s, null, null);
    }),
    (zh.prototype.unmount = Jj.prototype.unmount =
      function () {
        var t = this._internalRoot;
        if (t !== null) {
          this._internalRoot = null;
          var s = t.containerInfo;
          Sf(t.current, 2, null, t, null, null), hh(), (s[zs] = null);
        }
      });
  function zh(t) {
    this._internalRoot = t;
  }
  zh.prototype.unstable_scheduleHydration = function (t) {
    if (t) {
      var s = yn();
      t = { blockedOn: null, target: t, priority: s };
      for (var a = 0; a < Zc.length && s !== 0 && s < Zc[a].priority; a++);
      Zc.splice(a, 0, t), a === 0 && Df(t);
    }
  };
  var Zf = i.version;
  if (Zf !== "19.2.0") throw Error(c(527, Zf, "19.2.0"));
  Y.findDOMNode = function (t) {
    var s = t._reactInternals;
    if (s === void 0)
      throw typeof t.render == "function"
        ? Error(c(188))
        : ((t = Object.keys(t).join(",")), Error(c(268, t)));
    return ((t = p(s)), (t = t !== null ? y(t) : null), (t = t === null ? null : t.stateNode), t);
  };
  var ZS = {
    bundleType: 0,
    version: "19.2.0",
    rendererPackageName: "react-dom",
    currentDispatcherRef: B,
    reconcilerVersion: "19.2.0",
  };
  if (typeof __REACT_DEVTOOLS_GLOBAL_HOOK__ < "u") {
    var Rh = __REACT_DEVTOOLS_GLOBAL_HOOK__;
    if (!Rh.isDisabled && Rh.supportsFiber)
      try {
        (et = Rh.inject(ZS)), (at = Rh);
      } catch {}
  }
  return (
    (du.createRoot = function (t, s) {
      if (!u(t)) throw Error(c(299));
      var a = !1,
        o = "",
        m = Hb,
        f = Gb,
        R = Yb;
      return (
        s != null &&
          (s.unstable_strictMode === !0 && (a = !0),
          s.identifierPrefix !== void 0 && (o = s.identifierPrefix),
          s.onUncaughtError !== void 0 && (m = s.onUncaughtError),
          s.onCaughtError !== void 0 && (f = s.onCaughtError),
          s.onRecoverableError !== void 0 && (R = s.onRecoverableError)),
        (s = If(t, 1, !1, null, null, a, o, null, m, f, R, Rf)),
        (t[zs] = s.current),
        Dj(t),
        new Jj(s)
      );
    }),
    (du.hydrateRoot = function (t, s, a) {
      if (!u(t)) throw Error(c(299));
      var o = !1,
        m = "",
        f = Hb,
        R = Gb,
        V = Yb,
        ue = null;
      return (
        a != null &&
          (a.unstable_strictMode === !0 && (o = !0),
          a.identifierPrefix !== void 0 && (m = a.identifierPrefix),
          a.onUncaughtError !== void 0 && (f = a.onUncaughtError),
          a.onCaughtError !== void 0 && (R = a.onCaughtError),
          a.onRecoverableError !== void 0 && (V = a.onRecoverableError),
          a.formState !== void 0 && (ue = a.formState)),
        (s = If(t, 1, !0, s, a ?? null, o, m, ue, f, R, V, Rf)),
        (s.context = Cf(null)),
        (a = s.current),
        (o = Za()),
        (o = ts(o)),
        (m = fc(o)),
        (m.callback = null),
        yc(a, m, o),
        (a = o),
        (s.current.lanes = a),
        Jt(s, a),
        Sr(s),
        (t[zs] = s.current),
        Dj(t),
        new zh(s)
      );
    }),
    (du.version = "19.2.0"),
    du
  );
}
var Ff;
function FS() {
  if (Ff) return $j.exports;
  Ff = 1;
  function l() {
    if (
      !(
        typeof __REACT_DEVTOOLS_GLOBAL_HOOK__ > "u" ||
        typeof __REACT_DEVTOOLS_GLOBAL_HOOK__.checkDCE != "function"
      )
    )
      try {
        __REACT_DEVTOOLS_GLOBAL_HOOK__.checkDCE(l);
      } catch (i) {
        console.error(i);
      }
  }
  return (l(), ($j.exports = WS()), $j.exports);
}
var ReactDOM = FS();
