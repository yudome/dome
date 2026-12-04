import QtQuick
import QtTest
import qs.ui

TestCase {
	name: "Slider"

	function make(props) {
		return slider.createObject(null, props);
	}

	Component {
		id: slider

		Slider {}
	}

	function test_stops() {
		const s = make({ stops: [{ label: "60", value: 60 }, { label: "120", value: 120 }, { label: "144", value: 144 }] });
		compare(s.normalize(120), 0.5);
		compare(s.normalize(130), 0.5);
		compare(s.valueAt(s.snap(0.8)), 144);
		compare(s.valueAt(0), 60);
		compare(s.unit(), 0.5);
	}

	function test_textStops() {
		const s = make({ stops: ["powersave", "balanced", "performance"] });
		compare(s.normalize("performance"), 1);
		compare(s.valueAt(s.snap(0.4)), "balanced");
	}

	function test_range() {
		const s = make({ from: 1, to: 2, stepSize: 0.25 });
		compare(s.normalize(1.5), 0.5);
		compare(s.valueAt(s.snap(0.6)), 1.5);
		compare(s.normalize(9), 1);
		compare(s.unit(), 0.25);
	}

	function test_free() {
		const s = make({ from: 0, to: 10 });
		fuzzyCompare(s.valueAt(0.37), 3.7, 1e-9);
	}
}
