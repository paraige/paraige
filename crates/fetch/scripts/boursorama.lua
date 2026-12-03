-- boursorama.com: last price of a stock (or any instrument page of the site).
-- Code: the Boursorama code found in the address of the page, e.g. 1rPMC for
-- https://www.boursorama.com/cours/1rPMC/ (LVMH). Same extraction as the Kotlin app.

return {
  name = "Boursorama",
  types = { "STOCK", "ETF" },
  help = {
    fr = "Dernier cours sur boursorama.com. Code : celui de l'adresse de la page (1rPMC pour boursorama.com/cours/1rPMC/).",
    en = "Last price on boursorama.com. Code: the one in the page address (1rPMC for boursorama.com/cours/1rPMC/).",
  },

  price = function(asset)
    local address = "https://www.boursorama.com/cours/" .. url.encode(asset.code) .. "/"
    local page = http.get(address)
    local text = html.select(page, "span[data-ist-last]")
    if text == nil then
      error("span[data-ist-last] not found on " .. address)
    end
    return num.parse(text)
  end,
}
