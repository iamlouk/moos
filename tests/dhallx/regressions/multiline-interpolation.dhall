-- RUN: %dhall --text < %s | FileCheck %s
-- CHECK: a x b
-- CHECK: c
''
      a ${"x"} b
      c
    ''
