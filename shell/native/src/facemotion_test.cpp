#include "facemotion.h"

#include <cstdio>

static int failed = 0;

static void check(bool ok, const char *what) {
	if (ok)
		return;
	std::printf("face: %s\n", what);
	++failed;
}

static double sum(const FaceMotion &face) {
	double total = 0;
	for (double weight : face.weights)
		total += weight;
	return total;
}

int main() {
	for (double hz : {60.0, 144.0, 280.0}) {
		FaceMotion bar;
		bar.calm = true;
		check(!bar.advance(1 / hz), "a still bar face asks for frames");

		bar.blink();
		int frames = 0;
		while (bar.advance(1 / hz) && frames < 10000)
			++frames;
		check(frames / hz < 0.35, "a blink keeps the bar awake");
		check(bar.open() == 1, "a blink leaves the eyes shut");

		FaceMotion error;
		error.calm = true;
		error.state = FaceMotion::Error;
		for (int i = 0; i < 2 * hz; ++i)
			error.advance(1 / hz);
		error.blink();
		check(!error.advance(1 / hz), "a late blink wakes the error face");

		bar.state = FaceMotion::Working;
		for (int i = 0; i < hz; ++i)
			check(bar.advance(1 / hz), "a working face stops moving");
		check(std::abs(sum(bar) - 1) < 1e-9, "the shapes do not add up");
		check(bar.weights[FaceMotion::Working] == 1, "the working shape never arrives");

		bar.state = FaceMotion::Idle;
		frames = 0;
		while (bar.advance(1 / hz) && frames < 10000)
			++frames;
		check(frames / hz < 1.5, "the bar never falls asleep again");
	}

	FaceMotion slow, fast;
	slow.state = fast.state = FaceMotion::Done;
	for (int i = 0; i < 6; ++i)
		slow.advance(1 / 60.0);
	for (int i = 0; i < 28; ++i)
		fast.advance(1 / 280.0);
	check(std::abs(slow.weights[FaceMotion::Done] - fast.weights[FaceMotion::Done]) < 1e-6, "speed depends on the refresh rate");

	FaceMotion wild;
	unsigned seed = 7;
	for (int i = 0; i < 200000; ++i) {
		seed = seed * 1103515245 + 12345;
		wild.state = FaceMotion::State((seed >> 16) % FaceMotion::Count);
		wild.calm = seed >> 20 & 1;
		wild.lookToX = (seed >> 8 & 255) / 127.5 - 1;
		wild.voiceTo = (seed >> 12 & 255) / 255.0;
		if (seed >> 24 & 1)
			wild.blink();
		wild.advance((seed >> 18 & 7) == 0 ? 90000 : (seed >> 10 & 63) / 1000.0);
		if (!(sum(wild) > 0.01 && sum(wild) < 1.6 && wild.clock >= 0 && wild.clock < FaceMotion::period && wild.open() >= 0 && wild.open() <= 1 && std::abs(wild.lookX) <= 1)) {
			check(false, "rapid changes break the motion");
			break;
		}
	}

	if (!failed)
		std::puts("face: motion holds");
	return failed ? 1 : 0;
}
