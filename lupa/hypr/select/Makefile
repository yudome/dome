OUT ?= $(or $(XDG_STATE_HOME),$(HOME)/.local/state)/yudae/build/lupa-select

CXX ?= g++

ifeq ($(CXX),g++)
    EXTRA_FLAGS = --no-gnu-unique
else
    EXTRA_FLAGS =
endif

CXXFLAGS ?= -O2
PLUGIN_FLAGS = $(CXXFLAGS) -shared -fPIC -std=c++2b -Wall -Wno-unused-variable $(EXTRA_FLAGS)
PLUGIN_FLAGS += $(shell pkg-config --cflags hyprland)
PLUGIN_LIBS = $(shell pkg-config --libs hyprland)

TARGET = $(OUT)/lupa-select.so

all: $(TARGET)

$(TARGET): main.cpp
	mkdir -p $(OUT)
	$(CXX) $(PLUGIN_FLAGS) main.cpp -o $(TARGET).new $(PLUGIN_LIBS)
	mv -f $(TARGET).new $(TARGET)

clean:
	rm -f $(TARGET) $(TARGET).new

.PHONY: all clean
