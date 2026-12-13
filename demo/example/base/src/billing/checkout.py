def tax_for(amount, rate):
    return round(amount * rate)


def place_order(amount, rate):
    priced = price_order(amount, rate)
    return charge_card(priced)


def preview_invoice(amount, rate):
    priced = price_order(amount, rate)
    return format_receipt(priced)


def price_order(amount, rate):
    tax = tax_for(amount, rate)
    return amount + tax


def charge_card(total):
    return capture(total)


def capture(total):
    return {"captured": total}
