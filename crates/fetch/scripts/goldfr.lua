-- gold.fr: price of a gold or silver product (coin, bar), premium included.
-- Code: the gold.fr identifier of the product, chosen from the catalog
-- (e.g. napoleon-or-20-francs-louis-or). Same extraction as the Kotlin app.

return {
  name = "gold.fr",
  types = { "GOLD", "SILVER" },
  help = {
    fr = "Prix d'achat gold.fr, prime comprise. Code : l'identifiant gold.fr du produit (choisi dans le catalogue).",
    en = "gold.fr buying price, premium included. Code: the gold.fr id of the product (chosen from the catalog).",
  },

  price = function(asset)
    local address
    if asset.type == "SILVER" then
      address = "https://www.gold.fr/cours-argent-prix-de-l-argent/" .. url.encode(asset.code) .. "/"
    else
      address = "https://www.gold.fr/" .. url.encode(asset.code) .. "/"
    end
    local page = http.get(address)
    local text = html.select(page, "span.amount")
    if text == nil then
      error("span.amount not found on " .. address)
    end
    return num.parse(text)
  end,
}
