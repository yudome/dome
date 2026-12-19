CXXFLAGS ?= -O2
all:
	$(CXX) -shared -fPIC -std=c++2b $(CXXFLAGS) main.cpp -o dome-hypr.so `pkg-config --cflags pixman-1 libdrm hyprland`
clean:
	rm -f dome-hypr.so
