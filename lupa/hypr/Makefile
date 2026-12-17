OUT ?= $(or $(XDG_STATE_HOME),$(HOME)/.local/state)/yudae/build/lupa

CXX ?= g++
CC ?= cc

ifeq ($(CXX),g++)
    EXTRA_FLAGS = --no-gnu-unique
else
    EXTRA_FLAGS =
endif

CXXFLAGS ?= -O2
PLUGIN_FLAGS = $(CXXFLAGS) -shared -fPIC -std=c++2b -Wall -Wno-unused-variable -D_GNU_SOURCE -Wl,-z,nodelete $(EXTRA_FLAGS)
PLUGIN_FLAGS += $(shell pkg-config --cflags hyprland)
PLUGIN_LIBS = $(shell pkg-config --libs hyprland)

TARGET = $(OUT)/lupa.so
CLIENT = $(OUT)/lupa-test

all: $(TARGET)

$(TARGET): lupa.cpp lupa_feedback.h ../core/include/lupa_proto.h
	mkdir -p $(OUT)
	$(CXX) $(PLUGIN_FLAGS) lupa.cpp -o $(TARGET).new $(PLUGIN_LIBS)
	mv -f $(TARGET).new $(TARGET)

client: $(CLIENT)

$(CLIENT): client.cpp lupa_feedback.h ../core/include/lupa_proto.h
	mkdir -p $(OUT)
	$(CXX) -O2 -std=c++2b -Wall -fno-exceptions -fno-rtti -D_GNU_SOURCE -c client.cpp -o $(CLIENT).o
	$(CC) $(CLIENT).o -o $(CLIENT).new
	mv -f $(CLIENT).new $(CLIENT)

clean:
	rm -f $(TARGET) $(TARGET).new $(CLIENT) $(CLIENT).new $(CLIENT).o

.PHONY: all client clean
