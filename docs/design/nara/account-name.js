const NaraAccountName = (() => {
  const limit = 14;
  const normalize = raw => String(raw ?? "").normalize("NFC").trim().replace(/ +/g, " ");
  const mark = raw => {
    const name = normalize(raw);
    return name.match(/^[a-z]{2}/i)?.[0].toUpperCase() ?? Array.from(name)[0] ?? "";
  };
  const validate = (raw, names) => {
    const name = normalize(raw);
    if (!name) return { ok: false, reason: raw ? "blank" : "empty", msg: "계정 이름을 입력해 주세요." };
    if (Array.from(name).length > limit || !/[\p{L}\p{N}]/u.test(name) || !/^[\p{L}\p{N} _.-]+$/u.test(name))
      return { ok: false, reason: "invalid", msg: "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력해 주세요." };
    if (/^(계정|account) *[0-9]+$/i.test(name))
      return { ok: false, reason: "reserved", msg: "자동으로 붙는 번호 대신 직접 정한 이름을 입력해 주세요." };
    if (names.some(other => normalize(other).toLowerCase() === name.toLowerCase()))
      return { ok: false, reason: "duplicate", msg: "이 서비스에서 이미 쓰는 이름이에요. 다른 이름을 입력해 주세요." };
    return { ok: true, name };
  };
  const badges = accounts => {
    if (accounts.length < 2) return accounts.map(account => ({ ...account, badge: "" }));
    const groups = new Map();
    for (const { alias, id } of accounts) {
      const key = mark(alias);
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push(id);
    }
    for (const ids of groups.values()) ids.sort();
    return accounts.map(account => {
      const key = mark(account.alias);
      const ids = groups.get(key);
      const badge = ids.length === 1 ? key : key + (ids.indexOf(account.id) + 1);
      return { ...account, badge: key ? badge : "#" + (ids.indexOf(account.id) + 1) };
    });
  };
  return { limit, normalize, mark, validate, badges };
})();
