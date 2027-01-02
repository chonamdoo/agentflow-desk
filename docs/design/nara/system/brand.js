const NaraBrand = (() => {
  const appLogoSrc = "gallery/images/nara-logo.svg";
  const providerLogoSrcs = [
    "gallery/images/provider-codex.webp",
    "gallery/images/provider-claude.png",
    "gallery/images/provider-agy.png",
  ];
  const serviceLogoSrcs = {
    gmail: "gallery/images/service-gmail.svg",
    slack: "gallery/images/service-slack.svg",
  };
  return {
    appLogo: appLogoSrc,
    providerLogos: providerLogoSrcs,
    serviceLogos: serviceLogoSrcs,
  };
})();
const appLogoSrc = NaraBrand.appLogo;
const providerLogoSrcs = NaraBrand.providerLogos;
const serviceLogoSrcs = NaraBrand.serviceLogos;
