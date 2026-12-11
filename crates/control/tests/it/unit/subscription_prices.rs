use mycelium_proto::routing::Price;
use mycelium_proto::routing::PricePeriod;
use mycelium_control::test_support::subscription_prices::*;

fn price(amount: f64, currency: &str, period: PricePeriod) -> Price {
    Price { amount, currency: currency.into(), period }
}

#[test]
fn a_yearly_price_is_a_twelfth_each_month() {
    assert_eq!(monthly_amount(&price(1800.0, "GBP", PricePeriod::Yearly)), 150.0);
    assert_eq!(monthly_amount(&price(150.0, "GBP", PricePeriod::Monthly)), 150.0);
}

#[test]
fn a_price_needs_a_positive_amount_and_a_three_letter_currency() {
    assert!(valid_price(price(0.0, "GBP", PricePeriod::Monthly)).is_err());
    assert!(valid_price(price(f64::NAN, "GBP", PricePeriod::Monthly)).is_err());
    assert!(valid_price(price(10.0, "pounds", PricePeriod::Monthly)).is_err());
    assert_eq!(valid_price(price(10.0, " gbp ", PricePeriod::Monthly)).unwrap().currency, "GBP");
}
