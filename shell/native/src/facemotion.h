#pragma once

#include <algorithm>
#include <array>
#include <cmath>

struct FaceMotion {
	enum State { Idle, Listening, Thinking, Working, Blocked, Error, Done, Controlling, Count };

	static constexpr double period = 62.83185307179586;
	static constexpr double blinkEvery = 2.6;
	static constexpr double blinkClose = 0.07;
	static constexpr double blinkOpen = 0.26;

	State state = Idle;
	bool calm = false;
	double voiceTo = 0;
	double lookToX = 0;
	double lookToY = 0;
	double leanTo = 0;

	std::array<double, Count> weights{1, 0, 0, 0, 0, 0, 0, 0};
	double clock = 0;
	double beat = blinkClose + blinkOpen;
	double voice = 0;
	double lookX = 0;
	double lookY = 0;
	double lean = 0;

	static bool ease(double &value, double to, double rate, double dt) {
		value += (to - value) * (1 - std::exp(-dt * rate));
		if (std::abs(to - value) < 0.001)
			value = to;
		return value != to;
	}

	double open() const {
		if (beat < blinkClose)
			return 1 - beat / blinkClose;
		if (beat < blinkClose + blinkOpen)
			return 1 - std::pow(1 - (beat - blinkClose) / blinkOpen, 3);
		return 1;
	}

	bool blinks() const { return state != Error && state != Working && state != Done && state != Controlling; }
	bool still() const { return calm && (state == Idle || state == Blocked || state == Error); }

	void blink() {
		if (blinks())
			beat = 0;
	}

	bool advance(double dt) {
		bool moving = false;
		for (int i = 0; i < Count; ++i)
			moving |= ease(weights[i], i == state ? 1 : 0, 10, dt);
		moving |= ease(voice, state == Listening ? voiceTo : 0, 16, dt);
		moving |= ease(lookX, lookToX, 12.5, dt);
		moving |= ease(lookY, lookToY, 12.5, dt);
		moving |= ease(lean, leanTo, 8, dt);
		beat += dt;
		if (still())
			return moving || beat < blinkClose + blinkOpen;
		if (beat >= blinkEvery)
			beat = std::fmod(beat, blinkEvery);
		clock = std::fmod(clock + dt, period);
		return true;
	}
};
