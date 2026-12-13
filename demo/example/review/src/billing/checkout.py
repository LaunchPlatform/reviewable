def tax_for(amount, rate):
    taxable = amount
    return round(taxable * rate)


def place_order(amount, rate, discount):
    priced = price_order(amount, rate, discount)
    return charge_card(priced)


def preview_invoice(amount, rate, discount):
    priced = price_order(amount, rate, discount)
    return format_receipt(priced)


def price_order(amount, rate, discount):
    discounted = apply_discount(amount, discount)
    tax = tax_for(discounted, rate)
    shipping = tax_for(discount, rate)
    return discounted + tax + shipping


def apply_discount(amount, discount):
    if discount > amount:
        return 0
    return amount - discount


def charge_card(total):
    return capture(total)


def capture(total):
    return {"captured": total}
