#!/usr/bin/env python3
"""Random sums, worked out by the engine and by Python's exact fractions.

Usage: calc_check.py path/to/examples/calc [count] [seed]
"""
import random
import subprocess
import sys
from decimal import Decimal, localcontext
from fractions import Fraction


def number(r):
    kind = r.randrange(4)
    if kind == 0:
        text = str(r.randrange(10))
    elif kind == 1:
        text = str(r.randrange(10 ** r.randrange(1, 13)))
    else:
        text = f"{r.randrange(10000)}.{r.randrange(10 ** r.randrange(1, 7))}"
    return text, Fraction(text)


def tree(r, depth):
    if depth == 0 or r.random() < 0.25:
        return number(r)
    op = r.choice("+-*/^")
    a, x = tree(r, depth - 1)
    if op == "^":
        n = r.randrange(-3, 6)
        if x == 0 and n < 0:
            n = 2
        return f"({a})^{n}" if n >= 0 else f"({a})^({n})", x**n
    b, y = tree(r, depth - 1)
    if op == "/" and y == 0:
        op = "+"
    value = {"+": lambda: x + y, "-": lambda: x - y, "*": lambda: x * y, "/": lambda: x / y}[op]()
    return f"({a}){op}({b})", value


def same(got, want):
    """The engine writes 16 digits or more; both are compared at 15."""
    with localcontext() as c:
        c.prec = 40
        w = Decimal(want.numerator) / Decimal(want.denominator)
        g = Decimal(got)
        if w == 0:
            return g == 0
        return abs(g - w) <= abs(w) * Decimal("1e-15")


def main():
    program = sys.argv[1]
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 3000
    r = random.Random(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
    cases = [tree(r, 4) for _ in range(count)]
    cases = [c for c in cases if c[1].numerator.bit_length() < 8000 and c[1].denominator.bit_length() < 8000]
    out = subprocess.run(
        [program], input="".join(c[0] + "\n" for c in cases), capture_output=True, text=True, timeout=120, check=True
    ).stdout.splitlines()
    assert len(out) == len(cases), f"{len(out)} answers for {len(cases)} sums"
    bad = [(q, g, w) for (q, w), g in zip(cases, out) if g.startswith("error") or not same(g, w)]
    for q, g, w in bad[:5]:
        print("WRONG", q, "gave", g, "wanted", float(w))
    print(f"calc_check: {len(cases) - len(bad)} of {len(cases)} agree")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
