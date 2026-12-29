"""Runs small tasks in order.

Each one can depend on others.
"""
from dataclasses import dataclass, field


@dataclass
class Task:
    name: str
    needs: list[str] = field(default_factory=list)

    def ready(self, done: set[str]) -> bool:
        return all(n in done for n in self.needs)


def order(tasks):
    done, out = set(), []
    while len(out) < len(tasks):
        ready = [t for t in tasks if t.name not in done and t.ready(done)]
        if not ready:
            raise ValueError("The tasks wait for each other")
        for t in ready:
            # Names are unique.
            done.add(t.name)
            out.append(t)
    return out


if __name__ == "__main__":
    print([t.name for t in order([Task("test", ["build"]), Task("build")])])
