-- RUN: not %dhall --normalize < %s 2>&1 | FileCheck %s
-- `as Bytes` is not supported on `text:` URLs (the scheme already means Text)
-- CHECK: `text:` imports only support `as Text`
text:./data/example.txt as Bytes
