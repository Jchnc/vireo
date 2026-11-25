import threading
import time


class Point:
    def __init__(self, x, y):
        self.x = x
        self.y = y


def total(items):
    result = 0
    for item in items:
        result += item
    return result


def worker(name, seconds):
    for i in range(3):
        time.sleep(seconds)
        print(f"{name} tick {i}")


def main():
    print("starting")
    data = {"name": "demo", "points": [Point(1, 2), Point(3, 4)], "nested": {"a": [1, 2, {"deep": True}]}}
    values = [1, 2, 3, 4]
    for i in range(5):
        print("loop", i)
    t = threading.Thread(target=worker, args=("bg", 0.1), name="bg-thread")
    t.start()
    s = total(values)
    t.join()
    print("sum", s)
    raise ValueError("boom")


if __name__ == "__main__":
    main()
