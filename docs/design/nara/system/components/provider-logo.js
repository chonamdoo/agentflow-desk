function ProviderLogo({ i: l, n: i = 22 }) {
  return l > 3
    ? e.jsx(Mm, { size: i })
    : l === 3
      ? e.jsx("span", { className: "letter", style: { width: i, height: i }, children: "G" })
      : e.jsx("img", { alt: "", className: "logo", src: providerLogoSrcs[l], width: i, height: i });
}
