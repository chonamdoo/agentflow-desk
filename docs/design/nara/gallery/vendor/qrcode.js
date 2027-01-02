var xd = {};
var zp;
var cv;
function qD() {
  return (
    cv ||
      ((cv = 1),
      (zp = function () {
        return typeof Promise == "function" && Promise.prototype && Promise.prototype.then;
      })),
    zp
  );
}
var Rp = {};
var Hc = {};
var ov;
function Ao() {
  if (ov) return Hc;
  ov = 1;
  let l;
  const i = [
    0, 26, 44, 70, 100, 134, 172, 196, 242, 292, 346, 404, 466, 532, 581, 655, 733, 815, 901, 991,
    1085, 1156, 1258, 1364, 1474, 1588, 1706, 1828, 1921, 2051, 2185, 2323, 2465, 2611, 2761, 2876,
    3034, 3196, 3362, 3532, 3706,
  ];
  return (
    (Hc.getSymbolSize = function (c) {
      if (!c) throw new Error('"version" cannot be null or undefined');
      if (c < 1 || c > 40) throw new Error('"version" should be in range from 1 to 40');
      return c * 4 + 17;
    }),
    (Hc.getSymbolTotalCodewords = function (c) {
      return i[c];
    }),
    (Hc.getBCHDigit = function (r) {
      let c = 0;
      for (; r !== 0; ) c++, (r >>>= 1);
      return c;
    }),
    (Hc.setToSJISFunction = function (c) {
      if (typeof c != "function") throw new Error('"toSJISFunc" is not a valid function.');
      l = c;
    }),
    (Hc.isKanjiModeEnabled = function () {
      return typeof l < "u";
    }),
    (Hc.toSJIS = function (c) {
      return l(c);
    }),
    Hc
  );
}
var Zp = {};
var dv;
function Zm() {
  return (
    dv ||
      ((dv = 1),
      (function (l) {
        (l.L = { bit: 1 }), (l.M = { bit: 0 }), (l.Q = { bit: 3 }), (l.H = { bit: 2 });
        function i(r) {
          if (typeof r != "string") throw new Error("Param is not a string");
          switch (r.toLowerCase()) {
            case "l":
            case "low":
              return l.L;
            case "m":
            case "medium":
              return l.M;
            case "q":
            case "quartile":
              return l.Q;
            case "h":
            case "high":
              return l.H;
            default:
              throw new Error("Unknown EC Level: " + r);
          }
        }
        (l.isValid = function (c) {
          return c && typeof c.bit < "u" && c.bit >= 0 && c.bit < 4;
        }),
          (l.from = function (c, u) {
            if (l.isValid(c)) return c;
            try {
              return i(c);
            } catch {
              return u;
            }
          });
      })(Zp)),
    Zp
  );
}
var Ep;
var uv;
function XD() {
  if (uv) return Ep;
  uv = 1;
  function l() {
    (this.buffer = []), (this.length = 0);
  }
  return (
    (l.prototype = {
      get: function (i) {
        const r = Math.floor(i / 8);
        return ((this.buffer[r] >>> (7 - (i % 8))) & 1) === 1;
      },
      put: function (i, r) {
        for (let c = 0; c < r; c++) this.putBit(((i >>> (r - c - 1)) & 1) === 1);
      },
      getLengthInBits: function () {
        return this.length;
      },
      putBit: function (i) {
        const r = Math.floor(this.length / 8);
        this.buffer.length <= r && this.buffer.push(0),
          i && (this.buffer[r] |= 128 >>> (this.length % 8)),
          this.length++;
      },
    }),
    (Ep = l),
    Ep
  );
}
var Pp;
var hv;
function $D() {
  if (hv) return Pp;
  hv = 1;
  function l(i) {
    if (!i || i < 1) throw new Error("BitMatrix size must be defined and greater than 0");
    (this.size = i),
      (this.data = new Uint8Array(i * i)),
      (this.reservedBit = new Uint8Array(i * i));
  }
  return (
    (l.prototype.set = function (i, r, c, u) {
      const d = i * this.size + r;
      (this.data[d] = c), u && (this.reservedBit[d] = !0);
    }),
    (l.prototype.get = function (i, r) {
      return this.data[i * this.size + r];
    }),
    (l.prototype.xor = function (i, r, c) {
      this.data[i * this.size + r] ^= c;
    }),
    (l.prototype.isReserved = function (i, r) {
      return this.reservedBit[i * this.size + r];
    }),
    (Pp = l),
    Pp
  );
}
var Bp = {};
var xv;
function _D() {
  return (
    xv ||
      ((xv = 1),
      (function (l) {
        const i = Ao().getSymbolSize;
        (l.getRowColCoords = function (c) {
          if (c === 1) return [];
          const u = Math.floor(c / 7) + 2,
            d = i(c),
            h = d === 145 ? 26 : Math.ceil((d - 13) / (2 * u - 2)) * 2,
            x = [d - 7];
          for (let j = 1; j < u - 1; j++) x[j] = x[j - 1] - h;
          return (x.push(6), x.reverse());
        }),
          (l.getPositions = function (c) {
            const u = [],
              d = l.getRowColCoords(c),
              h = d.length;
            for (let x = 0; x < h; x++)
              for (let j = 0; j < h; j++)
                (x === 0 && j === 0) ||
                  (x === 0 && j === h - 1) ||
                  (x === h - 1 && j === 0) ||
                  u.push([d[x], d[j]]);
            return u;
          });
      })(Bp)),
    Bp
  );
}
var Op = {};
var jv;
function e9() {
  if (jv) return Op;
  jv = 1;
  const l = Ao().getSymbolSize,
    i = 7;
  return (
    (Op.getPositions = function (c) {
      const u = l(c);
      return [
        [0, 0],
        [u - i, 0],
        [0, u - i],
      ];
    }),
    Op
  );
}
var Lp = {};
var pv;
function t9() {
  return (
    pv ||
      ((pv = 1),
      (function (l) {
        l.Patterns = {
          PATTERN000: 0,
          PATTERN001: 1,
          PATTERN010: 2,
          PATTERN011: 3,
          PATTERN100: 4,
          PATTERN101: 5,
          PATTERN110: 6,
          PATTERN111: 7,
        };
        const i = { N1: 3, N2: 3, N3: 40, N4: 10 };
        (l.isValid = function (u) {
          return u != null && u !== "" && !isNaN(u) && u >= 0 && u <= 7;
        }),
          (l.from = function (u) {
            return l.isValid(u) ? parseInt(u, 10) : void 0;
          }),
          (l.getPenaltyN1 = function (u) {
            const d = u.size;
            let h = 0,
              x = 0,
              j = 0,
              p = null,
              y = null;
            for (let g = 0; g < d; g++) {
              (x = j = 0), (p = y = null);
              for (let S = 0; S < d; S++) {
                let v = u.get(g, S);
                v === p ? x++ : (x >= 5 && (h += i.N1 + (x - 5)), (p = v), (x = 1)),
                  (v = u.get(S, g)),
                  v === y ? j++ : (j >= 5 && (h += i.N1 + (j - 5)), (y = v), (j = 1));
              }
              x >= 5 && (h += i.N1 + (x - 5)), j >= 5 && (h += i.N1 + (j - 5));
            }
            return h;
          }),
          (l.getPenaltyN2 = function (u) {
            const d = u.size;
            let h = 0;
            for (let x = 0; x < d - 1; x++)
              for (let j = 0; j < d - 1; j++) {
                const p = u.get(x, j) + u.get(x, j + 1) + u.get(x + 1, j) + u.get(x + 1, j + 1);
                (p === 4 || p === 0) && h++;
              }
            return h * i.N2;
          }),
          (l.getPenaltyN3 = function (u) {
            const d = u.size;
            let h = 0,
              x = 0,
              j = 0;
            for (let p = 0; p < d; p++) {
              x = j = 0;
              for (let y = 0; y < d; y++)
                (x = ((x << 1) & 2047) | u.get(p, y)),
                  y >= 10 && (x === 1488 || x === 93) && h++,
                  (j = ((j << 1) & 2047) | u.get(y, p)),
                  y >= 10 && (j === 1488 || j === 93) && h++;
            }
            return h * i.N3;
          }),
          (l.getPenaltyN4 = function (u) {
            let d = 0;
            const h = u.data.length;
            for (let j = 0; j < h; j++) d += u.data[j];
            return Math.abs(Math.ceil((d * 100) / h / 5) - 10) * i.N4;
          });
        function r(c, u, d) {
          switch (c) {
            case l.Patterns.PATTERN000:
              return (u + d) % 2 === 0;
            case l.Patterns.PATTERN001:
              return u % 2 === 0;
            case l.Patterns.PATTERN010:
              return d % 3 === 0;
            case l.Patterns.PATTERN011:
              return (u + d) % 3 === 0;
            case l.Patterns.PATTERN100:
              return (Math.floor(u / 2) + Math.floor(d / 3)) % 2 === 0;
            case l.Patterns.PATTERN101:
              return ((u * d) % 2) + ((u * d) % 3) === 0;
            case l.Patterns.PATTERN110:
              return (((u * d) % 2) + ((u * d) % 3)) % 2 === 0;
            case l.Patterns.PATTERN111:
              return (((u * d) % 3) + ((u + d) % 2)) % 2 === 0;
            default:
              throw new Error("bad maskPattern:" + c);
          }
        }
        (l.applyMask = function (u, d) {
          const h = d.size;
          for (let x = 0; x < h; x++)
            for (let j = 0; j < h; j++) d.isReserved(j, x) || d.xor(j, x, r(u, j, x));
        }),
          (l.getBestMask = function (u, d) {
            const h = Object.keys(l.Patterns).length;
            let x = 0,
              j = 1 / 0;
            for (let p = 0; p < h; p++) {
              d(p), l.applyMask(p, u);
              const y =
                l.getPenaltyN1(u) + l.getPenaltyN2(u) + l.getPenaltyN3(u) + l.getPenaltyN4(u);
              l.applyMask(p, u), y < j && ((j = y), (x = p));
            }
            return x;
          });
      })(Lp)),
    Lp
  );
}
var $h = {};
var mv;
function YC() {
  if (mv) return $h;
  mv = 1;
  const l = Zm(),
    i = [
      1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 1, 2, 2, 4, 1, 2, 4, 4, 2, 4, 4, 4, 2, 4, 6, 5, 2, 4, 6,
      6, 2, 5, 8, 8, 4, 5, 8, 8, 4, 5, 8, 11, 4, 8, 10, 11, 4, 9, 12, 16, 4, 9, 16, 16, 6, 10, 12,
      18, 6, 10, 17, 16, 6, 11, 16, 19, 6, 13, 18, 21, 7, 14, 21, 25, 8, 16, 20, 25, 8, 17, 23, 25,
      9, 17, 23, 34, 9, 18, 25, 30, 10, 20, 27, 32, 12, 21, 29, 35, 12, 23, 34, 37, 12, 25, 34, 40,
      13, 26, 35, 42, 14, 28, 38, 45, 15, 29, 40, 48, 16, 31, 43, 51, 17, 33, 45, 54, 18, 35, 48,
      57, 19, 37, 51, 60, 19, 38, 53, 63, 20, 40, 56, 66, 21, 43, 59, 70, 22, 45, 62, 74, 24, 47,
      65, 77, 25, 49, 68, 81,
    ],
    r = [
      7, 10, 13, 17, 10, 16, 22, 28, 15, 26, 36, 44, 20, 36, 52, 64, 26, 48, 72, 88, 36, 64, 96,
      112, 40, 72, 108, 130, 48, 88, 132, 156, 60, 110, 160, 192, 72, 130, 192, 224, 80, 150, 224,
      264, 96, 176, 260, 308, 104, 198, 288, 352, 120, 216, 320, 384, 132, 240, 360, 432, 144, 280,
      408, 480, 168, 308, 448, 532, 180, 338, 504, 588, 196, 364, 546, 650, 224, 416, 600, 700, 224,
      442, 644, 750, 252, 476, 690, 816, 270, 504, 750, 900, 300, 560, 810, 960, 312, 588, 870,
      1050, 336, 644, 952, 1110, 360, 700, 1020, 1200, 390, 728, 1050, 1260, 420, 784, 1140, 1350,
      450, 812, 1200, 1440, 480, 868, 1290, 1530, 510, 924, 1350, 1620, 540, 980, 1440, 1710, 570,
      1036, 1530, 1800, 570, 1064, 1590, 1890, 600, 1120, 1680, 1980, 630, 1204, 1770, 2100, 660,
      1260, 1860, 2220, 720, 1316, 1950, 2310, 750, 1372, 2040, 2430,
    ];
  return (
    ($h.getBlocksCount = function (u, d) {
      switch (d) {
        case l.L:
          return i[(u - 1) * 4 + 0];
        case l.M:
          return i[(u - 1) * 4 + 1];
        case l.Q:
          return i[(u - 1) * 4 + 2];
        case l.H:
          return i[(u - 1) * 4 + 3];
        default:
          return;
      }
    }),
    ($h.getTotalCodewordsCount = function (u, d) {
      switch (d) {
        case l.L:
          return r[(u - 1) * 4 + 0];
        case l.M:
          return r[(u - 1) * 4 + 1];
        case l.Q:
          return r[(u - 1) * 4 + 2];
        case l.H:
          return r[(u - 1) * 4 + 3];
        default:
          return;
      }
    }),
    $h
  );
}
var Hp = {};
var Cu = {};
var bv;
function s9() {
  if (bv) return Cu;
  bv = 1;
  const l = new Uint8Array(512),
    i = new Uint8Array(256);
  return (
    (function () {
      let c = 1;
      for (let u = 0; u < 255; u++) (l[u] = c), (i[c] = u), (c <<= 1), c & 256 && (c ^= 285);
      for (let u = 255; u < 512; u++) l[u] = l[u - 255];
    })(),
    (Cu.log = function (c) {
      if (c < 1) throw new Error("log(" + c + ")");
      return i[c];
    }),
    (Cu.exp = function (c) {
      return l[c];
    }),
    (Cu.mul = function (c, u) {
      return c === 0 || u === 0 ? 0 : l[i[c] + i[u]];
    }),
    Cu
  );
}
var gv;
function n9() {
  return (
    gv ||
      ((gv = 1),
      (function (l) {
        const i = s9();
        (l.mul = function (c, u) {
          const d = new Uint8Array(c.length + u.length - 1);
          for (let h = 0; h < c.length; h++)
            for (let x = 0; x < u.length; x++) d[h + x] ^= i.mul(c[h], u[x]);
          return d;
        }),
          (l.mod = function (c, u) {
            let d = new Uint8Array(c);
            for (; d.length - u.length >= 0; ) {
              const h = d[0];
              for (let j = 0; j < u.length; j++) d[j] ^= i.mul(u[j], h);
              let x = 0;
              for (; x < d.length && d[x] === 0; ) x++;
              d = d.slice(x);
            }
            return d;
          }),
          (l.generateECPolynomial = function (c) {
            let u = new Uint8Array([1]);
            for (let d = 0; d < c; d++) u = l.mul(u, new Uint8Array([1, i.exp(d)]));
            return u;
          });
      })(Hp)),
    Hp
  );
}
var Gp;
var fv;
function l9() {
  if (fv) return Gp;
  fv = 1;
  const l = n9();
  function i(r) {
    (this.genPoly = void 0), (this.degree = r), this.degree && this.initialize(this.degree);
  }
  return (
    (i.prototype.initialize = function (c) {
      (this.degree = c), (this.genPoly = l.generateECPolynomial(this.degree));
    }),
    (i.prototype.encode = function (c) {
      if (!this.genPoly) throw new Error("Encoder not initialized");
      const u = new Uint8Array(c.length + this.degree);
      u.set(c);
      const d = l.mod(u, this.genPoly),
        h = this.degree - d.length;
      if (h > 0) {
        const x = new Uint8Array(this.degree);
        return (x.set(d, h), x);
      }
      return d;
    }),
    (Gp = i),
    Gp
  );
}
var Yp = {};
var Wp = {};
var Fp = {};
var yv;
function WC() {
  return (
    yv ||
      ((yv = 1),
      (Fp.isValid = function (i) {
        return !isNaN(i) && i >= 1 && i <= 40;
      })),
    Fp
  );
}
var Ar = {};
var vv;
function FC() {
  if (vv) return Ar;
  vv = 1;
  const l = "[0-9]+",
    i = "[A-Z $%*+\\-./:]+";
  let r =
    "(?:[u3000-u303F]|[u3040-u309F]|[u30A0-u30FF]|[uFF00-uFFEF]|[u4E00-u9FAF]|[u2605-u2606]|[u2190-u2195]|u203B|[u2010u2015u2018u2019u2025u2026u201Cu201Du2225u2260]|[u0391-u0451]|[u00A7u00A8u00B1u00B4u00D7u00F7])+";
  r = r.replace(/u/g, "\\u");
  const c =
    "(?:(?![A-Z0-9 $%*+\\-./:]|" +
    r +
    `)(?:.|[\r
]))+`;
  (Ar.KANJI = new RegExp(r, "g")),
    (Ar.BYTE_KANJI = new RegExp("[^A-Z0-9 $%*+\\-./:]+", "g")),
    (Ar.BYTE = new RegExp(c, "g")),
    (Ar.NUMERIC = new RegExp(l, "g")),
    (Ar.ALPHANUMERIC = new RegExp(i, "g"));
  const u = new RegExp("^" + r + "$"),
    d = new RegExp("^" + l + "$"),
    h = new RegExp("^[A-Z0-9 $%*+\\-./:]+$");
  return (
    (Ar.testKanji = function (j) {
      return u.test(j);
    }),
    (Ar.testNumeric = function (j) {
      return d.test(j);
    }),
    (Ar.testAlphanumeric = function (j) {
      return h.test(j);
    }),
    Ar
  );
}
var Iv;
function Do() {
  return (
    Iv ||
      ((Iv = 1),
      (function (l) {
        const i = WC(),
          r = FC();
        (l.NUMERIC = { id: "Numeric", bit: 1, ccBits: [10, 12, 14] }),
          (l.ALPHANUMERIC = { id: "Alphanumeric", bit: 2, ccBits: [9, 11, 13] }),
          (l.BYTE = { id: "Byte", bit: 4, ccBits: [8, 16, 16] }),
          (l.KANJI = { id: "Kanji", bit: 8, ccBits: [8, 10, 12] }),
          (l.MIXED = { bit: -1 }),
          (l.getCharCountIndicator = function (d, h) {
            if (!d.ccBits) throw new Error("Invalid mode: " + d);
            if (!i.isValid(h)) throw new Error("Invalid version: " + h);
            return h >= 1 && h < 10 ? d.ccBits[0] : h < 27 ? d.ccBits[1] : d.ccBits[2];
          }),
          (l.getBestModeForData = function (d) {
            return r.testNumeric(d)
              ? l.NUMERIC
              : r.testAlphanumeric(d)
                ? l.ALPHANUMERIC
                : r.testKanji(d)
                  ? l.KANJI
                  : l.BYTE;
          }),
          (l.toString = function (d) {
            if (d && d.id) return d.id;
            throw new Error("Invalid mode");
          }),
          (l.isValid = function (d) {
            return d && d.bit && d.ccBits;
          });
        function c(u) {
          if (typeof u != "string") throw new Error("Param is not a string");
          switch (u.toLowerCase()) {
            case "numeric":
              return l.NUMERIC;
            case "alphanumeric":
              return l.ALPHANUMERIC;
            case "kanji":
              return l.KANJI;
            case "byte":
              return l.BYTE;
            default:
              throw new Error("Unknown mode: " + u);
          }
        }
        l.from = function (d, h) {
          if (l.isValid(d)) return d;
          try {
            return c(d);
          } catch {
            return h;
          }
        };
      })(Wp)),
    Wp
  );
}
var Cv;
function i9() {
  return (
    Cv ||
      ((Cv = 1),
      (function (l) {
        const i = Ao(),
          r = YC(),
          c = Zm(),
          u = Do(),
          d = WC(),
          h = 7973,
          x = i.getBCHDigit(h);
        function j(S, v, k) {
          for (let A = 1; A <= 40; A++) if (v <= l.getCapacity(A, k, S)) return A;
        }
        function p(S, v) {
          return u.getCharCountIndicator(S, v) + 4;
        }
        function y(S, v) {
          let k = 0;
          return (
            S.forEach(function (A) {
              const z = p(A.mode, v);
              k += z + A.getBitsLength();
            }),
            k
          );
        }
        function g(S, v) {
          for (let k = 1; k <= 40; k++) if (y(S, k) <= l.getCapacity(k, v, u.MIXED)) return k;
        }
        (l.from = function (v, k) {
          return d.isValid(v) ? parseInt(v, 10) : k;
        }),
          (l.getCapacity = function (v, k, A) {
            if (!d.isValid(v)) throw new Error("Invalid QR Code version");
            typeof A > "u" && (A = u.BYTE);
            const z = i.getSymbolTotalCodewords(v),
              w = r.getTotalCodewordsCount(v, k),
              N = (z - w) * 8;
            if (A === u.MIXED) return N;
            const T = N - p(A, v);
            switch (A) {
              case u.NUMERIC:
                return Math.floor((T / 10) * 3);
              case u.ALPHANUMERIC:
                return Math.floor((T / 11) * 2);
              case u.KANJI:
                return Math.floor(T / 13);
              case u.BYTE:
              default:
                return Math.floor(T / 8);
            }
          }),
          (l.getBestVersionForData = function (v, k) {
            let A;
            const z = c.from(k, c.M);
            if (Array.isArray(v)) {
              if (v.length > 1) return g(v, z);
              if (v.length === 0) return 1;
              A = v[0];
            } else A = v;
            return j(A.mode, A.getLength(), z);
          }),
          (l.getEncodedBits = function (v) {
            if (!d.isValid(v) || v < 7) throw new Error("Invalid QR Code version");
            let k = v << 12;
            for (; i.getBCHDigit(k) - x >= 0; ) k ^= h << (i.getBCHDigit(k) - x);
            return (v << 12) | k;
          });
      })(Yp)),
    Yp
  );
}
var Up = {};
var Sv;
function a9() {
  if (Sv) return Up;
  Sv = 1;
  const l = Ao(),
    i = 1335,
    r = 21522,
    c = l.getBCHDigit(i);
  return (
    (Up.getEncodedBits = function (d, h) {
      const x = (d.bit << 3) | h;
      let j = x << 10;
      for (; l.getBCHDigit(j) - c >= 0; ) j ^= i << (l.getBCHDigit(j) - c);
      return ((x << 10) | j) ^ r;
    }),
    Up
  );
}
var Qp = {};
var Vp;
var kv;
function r9() {
  if (kv) return Vp;
  kv = 1;
  const l = Do();
  function i(r) {
    (this.mode = l.NUMERIC), (this.data = r.toString());
  }
  return (
    (i.getBitsLength = function (c) {
      return 10 * Math.floor(c / 3) + (c % 3 ? (c % 3) * 3 + 1 : 0);
    }),
    (i.prototype.getLength = function () {
      return this.data.length;
    }),
    (i.prototype.getBitsLength = function () {
      return i.getBitsLength(this.data.length);
    }),
    (i.prototype.write = function (c) {
      let u, d, h;
      for (u = 0; u + 3 <= this.data.length; u += 3)
        (d = this.data.substr(u, 3)), (h = parseInt(d, 10)), c.put(h, 10);
      const x = this.data.length - u;
      x > 0 && ((d = this.data.substr(u)), (h = parseInt(d, 10)), c.put(h, x * 3 + 1));
    }),
    (Vp = i),
    Vp
  );
}
var Kp;
var Nv;
function c9() {
  if (Nv) return Kp;
  Nv = 1;
  const l = Do(),
    i = [
      "0",
      "1",
      "2",
      "3",
      "4",
      "5",
      "6",
      "7",
      "8",
      "9",
      "A",
      "B",
      "C",
      "D",
      "E",
      "F",
      "G",
      "H",
      "I",
      "J",
      "K",
      "L",
      "M",
      "N",
      "O",
      "P",
      "Q",
      "R",
      "S",
      "T",
      "U",
      "V",
      "W",
      "X",
      "Y",
      "Z",
      " ",
      "$",
      "%",
      "*",
      "+",
      "-",
      ".",
      "/",
      ":",
    ];
  function r(c) {
    (this.mode = l.ALPHANUMERIC), (this.data = c);
  }
  return (
    (r.getBitsLength = function (u) {
      return 11 * Math.floor(u / 2) + 6 * (u % 2);
    }),
    (r.prototype.getLength = function () {
      return this.data.length;
    }),
    (r.prototype.getBitsLength = function () {
      return r.getBitsLength(this.data.length);
    }),
    (r.prototype.write = function (u) {
      let d;
      for (d = 0; d + 2 <= this.data.length; d += 2) {
        let h = i.indexOf(this.data[d]) * 45;
        (h += i.indexOf(this.data[d + 1])), u.put(h, 11);
      }
      this.data.length % 2 && u.put(i.indexOf(this.data[d]), 6);
    }),
    (Kp = r),
    Kp
  );
}
var Jp;
var wv;
function o9() {
  if (wv) return Jp;
  wv = 1;
  const l = Do();
  function i(r) {
    (this.mode = l.BYTE),
      typeof r == "string"
        ? (this.data = new TextEncoder().encode(r))
        : (this.data = new Uint8Array(r));
  }
  return (
    (i.getBitsLength = function (c) {
      return c * 8;
    }),
    (i.prototype.getLength = function () {
      return this.data.length;
    }),
    (i.prototype.getBitsLength = function () {
      return i.getBitsLength(this.data.length);
    }),
    (i.prototype.write = function (r) {
      for (let c = 0, u = this.data.length; c < u; c++) r.put(this.data[c], 8);
    }),
    (Jp = i),
    Jp
  );
}
var qp;
var Mv;
function d9() {
  if (Mv) return qp;
  Mv = 1;
  const l = Do(),
    i = Ao();
  function r(c) {
    (this.mode = l.KANJI), (this.data = c);
  }
  return (
    (r.getBitsLength = function (u) {
      return u * 13;
    }),
    (r.prototype.getLength = function () {
      return this.data.length;
    }),
    (r.prototype.getBitsLength = function () {
      return r.getBitsLength(this.data.length);
    }),
    (r.prototype.write = function (c) {
      let u;
      for (u = 0; u < this.data.length; u++) {
        let d = i.toSJIS(this.data[u]);
        if (d >= 33088 && d <= 40956) d -= 33088;
        else if (d >= 57408 && d <= 60351) d -= 49472;
        else
          throw new Error(
            "Invalid SJIS character: " +
              this.data[u] +
              `
Make sure your charset is UTF-8`,
          );
        (d = ((d >>> 8) & 255) * 192 + (d & 255)), c.put(d, 13);
      }
    }),
    (qp = r),
    qp
  );
}
var Xp = { exports: {} };
var Av;
function u9() {
  return (
    Av ||
      ((Av = 1),
      (function (l) {
        var i = {
          single_source_shortest_paths: function (r, c, u) {
            var d = {},
              h = {};
            h[c] = 0;
            var x = i.PriorityQueue.make();
            x.push(c, 0);
            for (var j, p, y, g, S, v, k, A, z; !x.empty(); ) {
              (j = x.pop()), (p = j.value), (g = j.cost), (S = r[p] || {});
              for (y in S)
                S.hasOwnProperty(y) &&
                  ((v = S[y]),
                  (k = g + v),
                  (A = h[y]),
                  (z = typeof h[y] > "u"),
                  (z || A > k) && ((h[y] = k), x.push(y, k), (d[y] = p)));
            }
            if (typeof u < "u" && typeof h[u] > "u") {
              var w = ["Could not find a path from ", c, " to ", u, "."].join("");
              throw new Error(w);
            }
            return d;
          },
          extract_shortest_path_from_predecessor_list: function (r, c) {
            for (var u = [], d = c; d; ) u.push(d), r[d], (d = r[d]);
            return (u.reverse(), u);
          },
          find_path: function (r, c, u) {
            var d = i.single_source_shortest_paths(r, c, u);
            return i.extract_shortest_path_from_predecessor_list(d, u);
          },
          PriorityQueue: {
            make: function (r) {
              var c = i.PriorityQueue,
                u = {},
                d;
              r = r || {};
              for (d in c) c.hasOwnProperty(d) && (u[d] = c[d]);
              return ((u.queue = []), (u.sorter = r.sorter || c.default_sorter), u);
            },
            default_sorter: function (r, c) {
              return r.cost - c.cost;
            },
            push: function (r, c) {
              var u = { value: r, cost: c };
              this.queue.push(u), this.queue.sort(this.sorter);
            },
            pop: function () {
              return this.queue.shift();
            },
            empty: function () {
              return this.queue.length === 0;
            },
          },
        };
        l.exports = i;
      })(Xp)),
    Xp.exports
  );
}
var Dv;
function h9() {
  return (
    Dv ||
      ((Dv = 1),
      (function (l) {
        const i = Do(),
          r = r9(),
          c = c9(),
          u = o9(),
          d = d9(),
          h = FC(),
          x = Ao(),
          j = u9();
        function p(w) {
          return unescape(encodeURIComponent(w)).length;
        }
        function y(w, N, T) {
          const D = [];
          let Z;
          for (; (Z = w.exec(T)) !== null; )
            D.push({ data: Z[0], index: Z.index, mode: N, length: Z[0].length });
          return D;
        }
        function g(w) {
          const N = y(h.NUMERIC, i.NUMERIC, w),
            T = y(h.ALPHANUMERIC, i.ALPHANUMERIC, w);
          let D, Z;
          return (
            x.isKanjiModeEnabled()
              ? ((D = y(h.BYTE, i.BYTE, w)), (Z = y(h.KANJI, i.KANJI, w)))
              : ((D = y(h.BYTE_KANJI, i.BYTE, w)), (Z = [])),
            N.concat(T, D, Z)
              .sort(function (U, W) {
                return U.index - W.index;
              })
              .map(function (U) {
                return { data: U.data, mode: U.mode, length: U.length };
              })
          );
        }
        function S(w, N) {
          switch (N) {
            case i.NUMERIC:
              return r.getBitsLength(w);
            case i.ALPHANUMERIC:
              return c.getBitsLength(w);
            case i.KANJI:
              return d.getBitsLength(w);
            case i.BYTE:
              return u.getBitsLength(w);
          }
        }
        function v(w) {
          return w.reduce(function (N, T) {
            const D = N.length - 1 >= 0 ? N[N.length - 1] : null;
            return D && D.mode === T.mode ? ((N[N.length - 1].data += T.data), N) : (N.push(T), N);
          }, []);
        }
        function k(w) {
          const N = [];
          for (let T = 0; T < w.length; T++) {
            const D = w[T];
            switch (D.mode) {
              case i.NUMERIC:
                N.push([
                  D,
                  { data: D.data, mode: i.ALPHANUMERIC, length: D.length },
                  { data: D.data, mode: i.BYTE, length: D.length },
                ]);
                break;
              case i.ALPHANUMERIC:
                N.push([D, { data: D.data, mode: i.BYTE, length: D.length }]);
                break;
              case i.KANJI:
                N.push([D, { data: D.data, mode: i.BYTE, length: p(D.data) }]);
                break;
              case i.BYTE:
                N.push([{ data: D.data, mode: i.BYTE, length: p(D.data) }]);
            }
          }
          return N;
        }
        function A(w, N) {
          const T = {},
            D = { start: {} };
          let Z = ["start"];
          for (let H = 0; H < w.length; H++) {
            const U = w[H],
              W = [];
            for (let q = 0; q < U.length; q++) {
              const oe = U[q],
                J = "" + H + q;
              W.push(J), (T[J] = { node: oe, lastCount: 0 }), (D[J] = {});
              for (let se = 0; se < Z.length; se++) {
                const X = Z[se];
                T[X] && T[X].node.mode === oe.mode
                  ? ((D[X][J] =
                      S(T[X].lastCount + oe.length, oe.mode) - S(T[X].lastCount, oe.mode)),
                    (T[X].lastCount += oe.length))
                  : (T[X] && (T[X].lastCount = oe.length),
                    (D[X][J] = S(oe.length, oe.mode) + 4 + i.getCharCountIndicator(oe.mode, N)));
              }
            }
            Z = W;
          }
          for (let H = 0; H < Z.length; H++) D[Z[H]].end = 0;
          return { map: D, table: T };
        }
        function z(w, N) {
          let T;
          const D = i.getBestModeForData(w);
          if (((T = i.from(N, D)), T !== i.BYTE && T.bit < D.bit))
            throw new Error(
              '"' +
                w +
                '" cannot be encoded with mode ' +
                i.toString(T) +
                `.
 Suggested mode is: ` +
                i.toString(D),
            );
          switch ((T === i.KANJI && !x.isKanjiModeEnabled() && (T = i.BYTE), T)) {
            case i.NUMERIC:
              return new r(w);
            case i.ALPHANUMERIC:
              return new c(w);
            case i.KANJI:
              return new d(w);
            case i.BYTE:
              return new u(w);
          }
        }
        (l.fromArray = function (N) {
          return N.reduce(function (T, D) {
            return (
              typeof D == "string" ? T.push(z(D, null)) : D.data && T.push(z(D.data, D.mode)), T
            );
          }, []);
        }),
          (l.fromString = function (N, T) {
            const D = g(N, x.isKanjiModeEnabled()),
              Z = k(D),
              H = A(Z, T),
              U = j.find_path(H.map, "start", "end"),
              W = [];
            for (let q = 1; q < U.length - 1; q++) W.push(H.table[U[q]].node);
            return l.fromArray(v(W));
          }),
          (l.rawSplit = function (N) {
            return l.fromArray(g(N, x.isKanjiModeEnabled()));
          });
      })(Qp)),
    Qp
  );
}
var Tv;
function x9() {
  if (Tv) return Rp;
  Tv = 1;
  const l = Ao(),
    i = Zm(),
    r = XD(),
    c = $D(),
    u = _D(),
    d = e9(),
    h = t9(),
    x = YC(),
    j = l9(),
    p = i9(),
    y = a9(),
    g = Do(),
    S = h9();
  function v(H, U) {
    const W = H.size,
      q = d.getPositions(U);
    for (let oe = 0; oe < q.length; oe++) {
      const J = q[oe][0],
        se = q[oe][1];
      for (let X = -1; X <= 7; X++)
        if (!(J + X <= -1 || W <= J + X))
          for (let F = -1; F <= 7; F++)
            se + F <= -1 ||
              W <= se + F ||
              ((X >= 0 && X <= 6 && (F === 0 || F === 6)) ||
              (F >= 0 && F <= 6 && (X === 0 || X === 6)) ||
              (X >= 2 && X <= 4 && F >= 2 && F <= 4)
                ? H.set(J + X, se + F, !0, !0)
                : H.set(J + X, se + F, !1, !0));
    }
  }
  function k(H) {
    const U = H.size;
    for (let W = 8; W < U - 8; W++) {
      const q = W % 2 === 0;
      H.set(W, 6, q, !0), H.set(6, W, q, !0);
    }
  }
  function A(H, U) {
    const W = u.getPositions(U);
    for (let q = 0; q < W.length; q++) {
      const oe = W[q][0],
        J = W[q][1];
      for (let se = -2; se <= 2; se++)
        for (let X = -2; X <= 2; X++)
          se === -2 || se === 2 || X === -2 || X === 2 || (se === 0 && X === 0)
            ? H.set(oe + se, J + X, !0, !0)
            : H.set(oe + se, J + X, !1, !0);
    }
  }
  function z(H, U) {
    const W = H.size,
      q = p.getEncodedBits(U);
    let oe, J, se;
    for (let X = 0; X < 18; X++)
      (oe = Math.floor(X / 3)),
        (J = (X % 3) + W - 8 - 3),
        (se = ((q >> X) & 1) === 1),
        H.set(oe, J, se, !0),
        H.set(J, oe, se, !0);
  }
  function w(H, U, W) {
    const q = H.size,
      oe = y.getEncodedBits(U, W);
    let J, se;
    for (J = 0; J < 15; J++)
      (se = ((oe >> J) & 1) === 1),
        J < 6
          ? H.set(J, 8, se, !0)
          : J < 8
            ? H.set(J + 1, 8, se, !0)
            : H.set(q - 15 + J, 8, se, !0),
        J < 8
          ? H.set(8, q - J - 1, se, !0)
          : J < 9
            ? H.set(8, 15 - J - 1 + 1, se, !0)
            : H.set(8, 15 - J - 1, se, !0);
    H.set(q - 8, 8, 1, !0);
  }
  function N(H, U) {
    const W = H.size;
    let q = -1,
      oe = W - 1,
      J = 7,
      se = 0;
    for (let X = W - 1; X > 0; X -= 2)
      for (X === 6 && X--; ; ) {
        for (let F = 0; F < 2; F++)
          if (!H.isReserved(oe, X - F)) {
            let de = !1;
            se < U.length && (de = ((U[se] >>> J) & 1) === 1),
              H.set(oe, X - F, de),
              J--,
              J === -1 && (se++, (J = 7));
          }
        if (((oe += q), oe < 0 || W <= oe)) {
          (oe -= q), (q = -q);
          break;
        }
      }
  }
  function T(H, U, W) {
    const q = new r();
    W.forEach(function (F) {
      q.put(F.mode.bit, 4), q.put(F.getLength(), g.getCharCountIndicator(F.mode, H)), F.write(q);
    });
    const oe = l.getSymbolTotalCodewords(H),
      J = x.getTotalCodewordsCount(H, U),
      se = (oe - J) * 8;
    for (q.getLengthInBits() + 4 <= se && q.put(0, 4); q.getLengthInBits() % 8 !== 0; ) q.putBit(0);
    const X = (se - q.getLengthInBits()) / 8;
    for (let F = 0; F < X; F++) q.put(F % 2 ? 17 : 236, 8);
    return D(q, H, U);
  }
  function D(H, U, W) {
    const q = l.getSymbolTotalCodewords(U),
      oe = x.getTotalCodewordsCount(U, W),
      J = q - oe,
      se = x.getBlocksCount(U, W),
      X = q % se,
      F = se - X,
      de = Math.floor(q / se),
      B = Math.floor(J / se),
      Y = B + 1,
      Q = de - B,
      ee = new j(Q);
    let ce = 0;
    const O = new Array(se),
      ne = new Array(se);
    let ie = 0;
    const E = new Uint8Array(H.buffer);
    for (let Ke = 0; Ke < se; Ke++) {
      const Xe = Ke < F ? B : Y;
      (O[Ke] = E.slice(ce, ce + Xe)),
        (ne[Ke] = ee.encode(O[Ke])),
        (ce += Xe),
        (ie = Math.max(ie, Xe));
    }
    const L = new Uint8Array(q);
    let re = 0,
      pe,
      Be;
    for (pe = 0; pe < ie; pe++)
      for (Be = 0; Be < se; Be++) pe < O[Be].length && (L[re++] = O[Be][pe]);
    for (pe = 0; pe < Q; pe++) for (Be = 0; Be < se; Be++) L[re++] = ne[Be][pe];
    return L;
  }
  function Z(H, U, W, q) {
    let oe;
    if (Array.isArray(H)) oe = S.fromArray(H);
    else if (typeof H == "string") {
      let de = U;
      if (!de) {
        const B = S.rawSplit(H);
        de = p.getBestVersionForData(B, W);
      }
      oe = S.fromString(H, de || 40);
    } else throw new Error("Invalid data");
    const J = p.getBestVersionForData(oe, W);
    if (!J) throw new Error("The amount of data is too big to be stored in a QR Code");
    if (!U) U = J;
    else if (U < J)
      throw new Error(
        `
The chosen QR Code version cannot contain this amount of data.
Minimum version required to store current data is: ` +
          J +
          `.
`,
      );
    const se = T(U, W, oe),
      X = l.getSymbolSize(U),
      F = new c(X);
    return (
      v(F, U),
      k(F),
      A(F, U),
      w(F, W, 0),
      U >= 7 && z(F, U),
      N(F, se),
      isNaN(q) && (q = h.getBestMask(F, w.bind(null, F, W))),
      h.applyMask(q, F),
      w(F, W, q),
      { modules: F, version: U, errorCorrectionLevel: W, maskPattern: q, segments: oe }
    );
  }
  return (
    (Rp.create = function (U, W) {
      if (typeof U > "u" || U === "") throw new Error("No input text");
      let q = i.M,
        oe,
        J;
      return (
        typeof W < "u" &&
          ((q = i.from(W.errorCorrectionLevel, i.M)),
          (oe = p.from(W.version)),
          (J = h.from(W.maskPattern)),
          W.toSJISFunc && l.setToSJISFunction(W.toSJISFunc)),
        Z(U, oe, q, J)
      );
    }),
    Rp
  );
}
var $p = {};
var _p = {};
var zv;
function UC() {
  return (
    zv ||
      ((zv = 1),
      (function (l) {
        function i(r) {
          if ((typeof r == "number" && (r = r.toString()), typeof r != "string"))
            throw new Error("Color should be defined as hex string");
          let c = r.slice().replace("#", "").split("");
          if (c.length < 3 || c.length === 5 || c.length > 8)
            throw new Error("Invalid hex color: " + r);
          (c.length === 3 || c.length === 4) &&
            (c = Array.prototype.concat.apply(
              [],
              c.map(function (d) {
                return [d, d];
              }),
            )),
            c.length === 6 && c.push("F", "F");
          const u = parseInt(c.join(""), 16);
          return {
            r: (u >> 24) & 255,
            g: (u >> 16) & 255,
            b: (u >> 8) & 255,
            a: u & 255,
            hex: "#" + c.slice(0, 6).join(""),
          };
        }
        (l.getOptions = function (c) {
          c || (c = {}), c.color || (c.color = {});
          const u = typeof c.margin > "u" || c.margin === null || c.margin < 0 ? 4 : c.margin,
            d = c.width && c.width >= 21 ? c.width : void 0,
            h = c.scale || 4;
          return {
            width: d,
            scale: d ? 4 : h,
            margin: u,
            color: { dark: i(c.color.dark || "#000000ff"), light: i(c.color.light || "#ffffffff") },
            type: c.type,
            rendererOpts: c.rendererOpts || {},
          };
        }),
          (l.getScale = function (c, u) {
            return u.width && u.width >= c + u.margin * 2 ? u.width / (c + u.margin * 2) : u.scale;
          }),
          (l.getImageWidth = function (c, u) {
            const d = l.getScale(c, u);
            return Math.floor((c + u.margin * 2) * d);
          }),
          (l.qrToImageData = function (c, u, d) {
            const h = u.modules.size,
              x = u.modules.data,
              j = l.getScale(h, d),
              p = Math.floor((h + d.margin * 2) * j),
              y = d.margin * j,
              g = [d.color.light, d.color.dark];
            for (let S = 0; S < p; S++)
              for (let v = 0; v < p; v++) {
                let k = (S * p + v) * 4,
                  A = d.color.light;
                if (S >= y && v >= y && S < p - y && v < p - y) {
                  const z = Math.floor((S - y) / j),
                    w = Math.floor((v - y) / j);
                  A = g[x[z * h + w] ? 1 : 0];
                }
                (c[k++] = A.r), (c[k++] = A.g), (c[k++] = A.b), (c[k] = A.a);
              }
          });
      })(_p)),
    _p
  );
}
var Rv;
function j9() {
  return (
    Rv ||
      ((Rv = 1),
      (function (l) {
        const i = UC();
        function r(u, d, h) {
          u.clearRect(0, 0, d.width, d.height),
            d.style || (d.style = {}),
            (d.height = h),
            (d.width = h),
            (d.style.height = h + "px"),
            (d.style.width = h + "px");
        }
        function c() {
          try {
            return document.createElement("canvas");
          } catch {
            throw new Error("You need to specify a canvas element");
          }
        }
        (l.render = function (d, h, x) {
          let j = x,
            p = h;
          typeof j > "u" && (!h || !h.getContext) && ((j = h), (h = void 0)),
            h || (p = c()),
            (j = i.getOptions(j));
          const y = i.getImageWidth(d.modules.size, j),
            g = p.getContext("2d"),
            S = g.createImageData(y, y);
          return (i.qrToImageData(S.data, d, j), r(g, p, y), g.putImageData(S, 0, 0), p);
        }),
          (l.renderToDataURL = function (d, h, x) {
            let j = x;
            typeof j > "u" && (!h || !h.getContext) && ((j = h), (h = void 0)), j || (j = {});
            const p = l.render(d, h, j),
              y = j.type || "image/png",
              g = j.rendererOpts || {};
            return p.toDataURL(y, g.quality);
          });
      })($p)),
    $p
  );
}
var em = {};
var Zv;
function p9() {
  if (Zv) return em;
  Zv = 1;
  const l = UC();
  function i(u, d) {
    const h = u.a / 255,
      x = d + '="' + u.hex + '"';
    return h < 1 ? x + " " + d + '-opacity="' + h.toFixed(2).slice(1) + '"' : x;
  }
  function r(u, d, h) {
    let x = u + d;
    return (typeof h < "u" && (x += " " + h), x);
  }
  function c(u, d, h) {
    let x = "",
      j = 0,
      p = !1,
      y = 0;
    for (let g = 0; g < u.length; g++) {
      const S = Math.floor(g % d),
        v = Math.floor(g / d);
      !S && !p && (p = !0),
        u[g]
          ? (y++,
            (g > 0 && S > 0 && u[g - 1]) ||
              ((x += p ? r("M", S + h, 0.5 + v + h) : r("m", j, 0)), (j = 0), (p = !1)),
            (S + 1 < d && u[g + 1]) || ((x += r("h", y)), (y = 0)))
          : j++;
    }
    return x;
  }
  return (
    (em.render = function (d, h, x) {
      const j = l.getOptions(h),
        p = d.modules.size,
        y = d.modules.data,
        g = p + j.margin * 2,
        S = j.color.light.a
          ? "<path " + i(j.color.light, "fill") + ' d="M0 0h' + g + "v" + g + 'H0z"/>'
          : "",
        v = "<path " + i(j.color.dark, "stroke") + ' d="' + c(y, p, j.margin) + '"/>',
        k = 'viewBox="0 0 ' + g + " " + g + '"',
        z =
          '<svg xmlns="http://www.w3.org/2000/svg" ' +
          (j.width ? 'width="' + j.width + '" height="' + j.width + '" ' : "") +
          k +
          ' shape-rendering="crispEdges">' +
          S +
          v +
          `</svg>
`;
      return (typeof x == "function" && x(null, z), z);
    }),
    em
  );
}
var Ev;
function m9() {
  if (Ev) return xd;
  Ev = 1;
  const l = qD(),
    i = x9(),
    r = j9(),
    c = p9();
  function u(d, h, x, j, p) {
    const y = [].slice.call(arguments, 1),
      g = y.length,
      S = typeof y[g - 1] == "function";
    if (!S && !l()) throw new Error("Callback required as last argument");
    if (S) {
      if (g < 2) throw new Error("Too few arguments provided");
      g === 2
        ? ((p = x), (x = h), (h = j = void 0))
        : g === 3 &&
          (h.getContext && typeof p > "u"
            ? ((p = j), (j = void 0))
            : ((p = j), (j = x), (x = h), (h = void 0)));
    } else {
      if (g < 1) throw new Error("Too few arguments provided");
      return (
        g === 1
          ? ((x = h), (h = j = void 0))
          : g === 2 && !h.getContext && ((j = x), (x = h), (h = void 0)),
        new Promise(function (v, k) {
          try {
            const A = i.create(x, j);
            v(d(A, h, j));
          } catch (A) {
            k(A);
          }
        })
      );
    }
    try {
      const v = i.create(x, j);
      p(null, d(v, h, j));
    } catch (v) {
      p(v);
    }
  }
  return (
    (xd.create = i.create),
    (xd.toCanvas = u.bind(null, r.render)),
    (xd.toDataURL = u.bind(null, r.renderToDataURL)),
    (xd.toString = u.bind(null, function (d, h, x) {
      return c.render(d, x);
    })),
    xd
  );
}
var b9 = m9();
const QRCode = Xv(b9);
