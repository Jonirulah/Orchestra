// The "CLI" a test gets when it sets no double of its own (see second-opinion-client.mjs): it fails at once.
// It exists so that no test can reach the real agy, claude or codex of the machine by accident: the server takes the
// first of its candidates that exists, and this one always does.
process.stderr.write('no CLI double set for this test: the test client never runs a real agy, claude or codex\n');
process.exit(97);
