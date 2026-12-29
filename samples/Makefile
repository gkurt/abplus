CC := clang
FLAGS = -O2 -Wall

# Builds the program.
all: main.o
	$(CC) $(FLAGS) -o app main.o

%.o: %.c
	$(CC) $(FLAGS) -c $<

clean:
	rm -f app *.o

.PHONY: all clean
