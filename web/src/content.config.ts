import { defineCollection, z } from 'astro:content';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';

export const collections = {
	docs: defineCollection({
		loader: docsLoader(),
		// `released` dates a changelog release; the feed reads it back.
		schema: docsSchema({ extend: z.object({ released: z.string().optional() }) }),
	}),
};
