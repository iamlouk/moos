-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListWithNewlineA.dhall | FileCheck %s

-- CHECK: {{\[\[1, 2, 3\], \[1, 2, 3\]\]}}
