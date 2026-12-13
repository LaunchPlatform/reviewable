fn tax_cents(amount: i64, rate: i64) -> i64 {
    amount * rate / 100
}

fn place_order(amount: i64, rate: i64) -> i64 {
    charge_card(price_order(amount, rate))
}

fn preview_total(amount: i64, rate: i64) -> i64 {
    price_order(amount, rate)
}

fn price_order(amount: i64, rate: i64) -> i64 {
    let tax = tax_cents(amount, rate);
    amount + tax
}

fn charge_card(total: i64) -> i64 {
    total
}

struct Lane {
    amount: i64,
    rate: i64,
}

impl eframe::App for Lane {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Lane");
            let total = preview_total(self.amount, self.rate);
            ui.label(summary::format_total(total));
            if ui.button("Place order").clicked() {
                let _due = place_order(self.amount, self.rate);
            }
        });
    }
}

fn main() {
    let app = Lane { amount: 2_000, rate: 8 };
    let _ = eframe::run_native(
        theme::WINDOW,
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(app))),
    );
}

mod summary;
mod theme;
