fn battery(s: &State) -> Node<State> {
    let amount = Box::column().color(color::RAISED).radius(radius::SMALL).child(Text::new(format!("{}", s.charge)).style(text::VALUE)).child(Text::new("left"));
    let mut all = Box::row().pad(space::LARGE).child(Icon::new(icon::BATTERY).color(color::GOOD)).child(Text::new("Battery"));
    all = all.child(amount);
    all.child(Press::new("Open", Box::row().pad_x(space::TINY).child(Text::new("Open"))).on_press(|s: &mut State, _| s.count += 1)).into()
}
