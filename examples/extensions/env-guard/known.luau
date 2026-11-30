-- Keys most projects set, with what each is for and a value to start from.

export type Known = { about: string, default: string }

local keys: { [string]: Known } = {
	PORT = { about = "The port the server listens on.", default = "3000" },
	HOST = { about = "The address the server binds to.", default = "127.0.0.1" },
	NODE_ENV = { about = "Whether the app runs for development, tests or production.", default = "development" },
	LOG_LEVEL = { about = "How much the app writes: error, warn, info, debug or trace.", default = "info" },
	DEBUG = { about = "Turns on extra output.", default = "false" },
	TZ = { about = "The time zone the process uses.", default = "UTC" },
	DATABASE_URL = {
		about = "The connection string of the database.",
		default = "postgres://user:password@localhost:5432/app",
	},
	REDIS_URL = { about = "The connection string of the cache.", default = "redis://localhost:6379" },
	API_URL = { about = "The address of the API the app talks to.", default = "http://localhost:8080" },
	SECRET_KEY = { about = "Signs sessions and tokens. Keep it out of version control.", default = "" },
}

return keys
