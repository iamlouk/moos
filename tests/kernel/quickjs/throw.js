// exception path: run-js must report the exception, not crash the kernel
print("before throw");
throw new Error("boom");
