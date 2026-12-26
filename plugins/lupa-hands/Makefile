OUT ?= $(or $(XDG_STATE_HOME),$(HOME)/.local/state)/yudae/build/lupa-hands

CXX ?= g++
CXXFLAGS ?= -O2
CXXFLAGS += -shared -fPIC -std=c++2b -Wall -Wno-unused-variable
CXXFLAGS += $(shell pkg-config --cflags hyprland xkbcommon)
LDLIBS += $(shell pkg-config --libs hyprland xkbcommon)

TARGET = $(OUT)/lupa-hands.bin

all: $(TARGET)

$(TARGET): main.cpp
	mkdir -p $(OUT)
	$(CXX) $(CXXFLAGS) main.cpp -o $(TARGET).new $(LDLIBS)
	mv -f $(TARGET).new $(TARGET)

clean:
	rm -f $(TARGET) $(TARGET).new

.PHONY: all clean
